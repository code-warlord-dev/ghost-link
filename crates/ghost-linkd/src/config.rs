//! Fail-fast TOML configuration for `ghost-linkd`.
//!
//! The configuration file holds non-secret runtime settings only: the Telegram
//! numeric allowlist, the loopback OpenCode base URL, trusted project
//! directories, and timeouts. Credentials are never stored here; see
//! `docs/secrets.md`.
//!
//! Loading is strict: unknown fields are rejected, every value is validated,
//! and validation errors never echo raw URLs, credentials, or project paths.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use ghost_link_core::{Redacted, split_model_arg};
use serde::Deserialize;
use thiserror::Error;
use url::{Host, Url};

/// Default timeout for a single HTTP request to the OpenCode backend, in seconds.
pub const DEFAULT_HTTP_REQUEST_SECS: u64 = 15;
/// Default lifetime of a Telegram confirmation button, in seconds.
pub const DEFAULT_CONFIRMATION_TTL_SECS: u64 = 300;
/// Default age after which a Telegram message is considered stale, in seconds.
pub const DEFAULT_STALE_MESSAGE_SECS: u64 = 300;
/// Maximum length of a project name in characters.
pub const MAX_PROJECT_NAME_CHARS: usize = 64;
/// Default enabled state for ingress rate limits.
pub const DEFAULT_RATE_LIMITS_ENABLED: bool = true;
/// Default capacity of the per-chat message token bucket.
pub const DEFAULT_RATE_LIMIT_MESSAGE_CAPACITY: u32 = 20;
/// Default message refill rate per minute.
pub const DEFAULT_RATE_LIMIT_MESSAGE_REFILL_PER_MIN: u32 = 30;
/// Default capacity of the per-chat callback token bucket.
pub const DEFAULT_RATE_LIMIT_CALLBACK_CAPACITY: u32 = 12;
/// Default callback refill rate per minute.
pub const DEFAULT_RATE_LIMIT_CALLBACK_REFILL_PER_MIN: u32 = 12;
/// Default capacity of the per-chat emergency token bucket.
pub const DEFAULT_RATE_LIMIT_EMERGENCY_CAPACITY: u32 = 5;
/// Default emergency refill rate per minute.
pub const DEFAULT_RATE_LIMIT_EMERGENCY_REFILL_PER_MIN: u32 = 5;
/// Maximum allowed token-bucket capacity.
pub const MAX_RATE_LIMIT_CAPACITY: u32 = 1000;
/// Maximum allowed refill rate per minute.
pub const MAX_RATE_LIMIT_REFILL_PER_MIN: u32 = 10_000;
/// Default reverse-mirror poll interval in milliseconds.
pub const DEFAULT_MIRROR_POLL_MS: u64 = 1000;
/// Minimum allowed reverse-mirror poll interval in milliseconds.
pub const MIN_MIRROR_POLL_MS: u64 = 750;
/// Maximum allowed reverse-mirror poll interval in milliseconds.
pub const MAX_MIRROR_POLL_MS: u64 = 5000;
/// Default global concurrency cap for reverse-mirror tasks.
pub const DEFAULT_MAX_CONCURRENT_MIRRORS: u32 = 4;
/// Minimum allowed global reverse-mirror concurrency cap.
pub const MIN_MAX_CONCURRENT_MIRRORS: u32 = 1;
/// Maximum allowed global reverse-mirror concurrency cap.
pub const MAX_MAX_CONCURRENT_MIRRORS: u32 = 32;
/// Default configured signature label for reverse-mirror messages.
pub const DEFAULT_INSTANCE_LABEL: &str = "GhostLink";
/// Maximum length of the configured reverse-mirror instance label.
pub const MAX_INSTANCE_LABEL_CHARS: usize = 32;

/// Validated runtime configuration.
#[derive(Clone, PartialEq, Eq)]
pub struct Config {
    /// Telegram access control settings.
    pub telegram: TelegramConfig,
    /// Local OpenCode backend connection settings.
    pub opencode: OpencodeConfig,
    /// Trusted projects keyed by short project name.
    pub projects: BTreeMap<String, PathBuf>,
    /// Timeout settings with defaults applied.
    pub timeouts: TimeoutsConfig,
    /// Ingress rate-limit settings (enabled by default).
    pub rate_limits: RateLimitsConfig,
    /// Voice transcription settings (disabled by default).
    pub voice: VoiceConfig,
    /// Reverse-mirror polling, concurrency, and signature settings.
    pub bridge: BridgeConfig,
}

/// Validated reverse-mirror (`[bridge]`) settings (ADR-0007 §3).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BridgeConfig {
    /// Poll interval in milliseconds (750-5000).
    pub mirror_poll_ms: u64,
    /// Global cap on concurrent reverse-mirror tasks (1-32).
    pub max_concurrent_mirrors: u32,
    /// Safe explicit signature label (1-32 ASCII `[A-Za-z0-9._-]` characters).
    pub instance_label: String,
}

impl Default for BridgeConfig {
    fn default() -> Self {
        Self {
            mirror_poll_ms: DEFAULT_MIRROR_POLL_MS,
            max_concurrent_mirrors: DEFAULT_MAX_CONCURRENT_MIRRORS,
            instance_label: DEFAULT_INSTANCE_LABEL.to_owned(),
        }
    }
}

/// Returns whether `label` is a valid reverse-mirror instance label.
pub fn is_valid_instance_label(label: &str) -> bool {
    !label.is_empty()
        && label.len() <= MAX_INSTANCE_LABEL_CHARS
        && label
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Validated ingress rate-limit settings (ADR-0007, invariant I15).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RateLimitsConfig {
    /// Whether ingress rate limiting is enforced. `false` bypasses limits for rollback.
    pub enabled: bool,
    /// Capacity of the per-chat message token bucket.
    pub message_capacity: u32,
    /// Message bucket refill rate per minute.
    pub message_refill_per_min: u32,
    /// Capacity of the per-chat callback token bucket.
    pub callback_capacity: u32,
    /// Callback bucket refill rate per minute.
    pub callback_refill_per_min: u32,
    /// Capacity of the per-chat emergency token bucket.
    pub emergency_capacity: u32,
    /// Emergency bucket refill rate per minute.
    pub emergency_refill_per_min: u32,
}

impl Default for RateLimitsConfig {
    fn default() -> Self {
        Self {
            enabled: DEFAULT_RATE_LIMITS_ENABLED,
            message_capacity: DEFAULT_RATE_LIMIT_MESSAGE_CAPACITY,
            message_refill_per_min: DEFAULT_RATE_LIMIT_MESSAGE_REFILL_PER_MIN,
            callback_capacity: DEFAULT_RATE_LIMIT_CALLBACK_CAPACITY,
            callback_refill_per_min: DEFAULT_RATE_LIMIT_CALLBACK_REFILL_PER_MIN,
            emergency_capacity: DEFAULT_RATE_LIMIT_EMERGENCY_CAPACITY,
            emergency_refill_per_min: DEFAULT_RATE_LIMIT_EMERGENCY_REFILL_PER_MIN,
        }
    }
}

/// Validated voice transcription settings.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct VoiceConfig {
    /// Explicitly opted-in transcription model reference `"provider/model"`.
    ///
    /// `None` (the default) disables voice transcription.
    pub transcription_model: Option<String>,
}

impl fmt::Debug for VoiceConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceConfig")
            .field(
                "transcription_model",
                &self.transcription_model.as_ref().map(|_| "[CONFIGURED]"),
            )
            .finish()
    }
}

/// Validated Telegram settings.
#[derive(Clone, PartialEq, Eq)]
pub struct TelegramConfig {
    /// Non-empty, unique numeric Telegram user IDs allowed to control the bot.
    pub allowed_user_ids: Vec<u64>,
}

/// Validated OpenCode backend settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpencodeConfig {
    /// Normalized loopback-only HTTP(S) base URL without credentials.
    pub url: Url,
}

/// Validated timeout settings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeoutsConfig {
    /// Timeout for a single HTTP request to the OpenCode backend, in seconds.
    pub http_request_secs: u64,
    /// Lifetime of a Telegram confirmation button, in seconds.
    pub confirmation_ttl_secs: u64,
    /// Age after which a Telegram message is considered stale, in seconds.
    pub stale_message_secs: u64,
}

impl Default for TimeoutsConfig {
    fn default() -> Self {
        Self {
            http_request_secs: DEFAULT_HTTP_REQUEST_SECS,
            confirmation_ttl_secs: DEFAULT_CONFIRMATION_TTL_SECS,
            stale_message_secs: DEFAULT_STALE_MESSAGE_SECS,
        }
    }
}

impl fmt::Debug for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Treat allowlist IDs and project names/paths as sensitive so even
        // `{:?}` formatting cannot leak them.
        f.debug_struct("Config")
            .field(
                "allowed_users",
                &Redacted::new(&self.telegram.allowed_user_ids),
            )
            .field("projects", &Redacted::new(&self.projects))
            .field("backend_host", &self.opencode.url.host_str())
            .field("backend_port", &self.opencode.url.port_or_known_default())
            .field("timeouts", &self.timeouts)
            .field("rate_limits", &self.rate_limits)
            .field("voice_enabled", &self.voice.transcription_model.is_some())
            .field("bridge", &self.bridge)
            .finish()
    }
}

/// Errors returned while reading, parsing, or validating configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The configuration file could not be read.
    #[error("failed to read configuration file `{path}`: {source}")]
    Read {
        /// Path of the configuration file.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The configuration file could not be loaded from disk.
    #[error("failed to load configuration from `{path}`: {source}")]
    Load {
        /// Path of the configuration file.
        path: PathBuf,
        /// Parse or validation error without file-path context.
        #[source]
        source: Box<ConfigError>,
    },
    /// The input is not valid TOML or does not match the schema.
    #[error("invalid TOML configuration: {message}")]
    Parse {
        /// Human-readable parse error without the offending input snippet.
        message: String,
    },
    /// The parsed configuration violates a validation rule.
    #[error("invalid configuration: {message}")]
    Validation {
        /// Validation rule failure without secrets or project paths.
        message: String,
    },
}

impl Config {
    /// Loads and validates a configuration file.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Read`] if the file cannot be read, or
    /// [`ConfigError::Load`] with the file path if parsing or validation fails.
    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        let contents = fs::read_to_string(path).map_err(|source| ConfigError::Read {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_toml_str(&contents).map_err(|source| ConfigError::Load {
            path: path.to_path_buf(),
            source: Box::new(source),
        })
    }

    /// Parses and validates configuration from a TOML string.
    ///
    /// # Errors
    ///
    /// Returns [`ConfigError::Parse`] for TOML or schema errors and
    /// [`ConfigError::Validation`] when a validation rule fails.
    pub fn from_toml_str(input: &str) -> Result<Self, ConfigError> {
        let raw: RawConfig = toml::from_str(input).map_err(|error| ConfigError::Parse {
            message: sanitize_toml_error(input, &error),
        })?;
        Self::from_raw(raw)
    }

    fn from_raw(raw: RawConfig) -> Result<Self, ConfigError> {
        let allowed_user_ids = validate_allowed_user_ids(raw.telegram.allowed_user_ids)?;
        let url = validate_url(&raw.opencode.url)?;
        let projects = validate_projects(raw.projects)?;
        let timeouts = validate_timeouts(raw.timeouts)?;
        let rate_limits = validate_rate_limits(raw.rate_limits)?;
        let voice = validate_voice(raw.voice)?;
        let bridge = validate_bridge(raw.bridge)?;

        Ok(Self {
            telegram: TelegramConfig { allowed_user_ids },
            opencode: OpencodeConfig { url },
            projects,
            timeouts,
            rate_limits,
            voice,
            bridge,
        })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    telegram: RawTelegram,
    opencode: RawOpencode,
    projects: BTreeMap<String, PathBuf>,
    #[serde(default)]
    timeouts: RawTimeouts,
    #[serde(default)]
    rate_limits: RawRateLimits,
    #[serde(default)]
    voice: RawVoice,
    #[serde(default)]
    bridge: RawBridge,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawTelegram {
    allowed_user_ids: Vec<u64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOpencode {
    url: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct RawTimeouts {
    http_request_secs: u64,
    confirmation_ttl_secs: u64,
    stale_message_secs: u64,
}

impl Default for RawTimeouts {
    fn default() -> Self {
        let defaults = TimeoutsConfig::default();
        Self {
            http_request_secs: defaults.http_request_secs,
            confirmation_ttl_secs: defaults.confirmation_ttl_secs,
            stale_message_secs: defaults.stale_message_secs,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct RawRateLimits {
    enabled: bool,
    message_capacity: i64,
    message_refill_per_min: i64,
    callback_capacity: i64,
    callback_refill_per_min: i64,
    emergency_capacity: i64,
    emergency_refill_per_min: i64,
}

impl Default for RawRateLimits {
    fn default() -> Self {
        let defaults = RateLimitsConfig::default();
        Self {
            enabled: defaults.enabled,
            message_capacity: i64::from(defaults.message_capacity),
            message_refill_per_min: i64::from(defaults.message_refill_per_min),
            callback_capacity: i64::from(defaults.callback_capacity),
            callback_refill_per_min: i64::from(defaults.callback_refill_per_min),
            emergency_capacity: i64::from(defaults.emergency_capacity),
            emergency_refill_per_min: i64::from(defaults.emergency_refill_per_min),
        }
    }
}

fn validate_rate_limits(raw: RawRateLimits) -> Result<RateLimitsConfig, ConfigError> {
    Ok(RateLimitsConfig {
        enabled: raw.enabled,
        message_capacity: validate_rate_limit_value(
            "message_capacity",
            raw.message_capacity,
            MAX_RATE_LIMIT_CAPACITY,
        )?,
        message_refill_per_min: validate_rate_limit_value(
            "message_refill_per_min",
            raw.message_refill_per_min,
            MAX_RATE_LIMIT_REFILL_PER_MIN,
        )?,
        callback_capacity: validate_rate_limit_value(
            "callback_capacity",
            raw.callback_capacity,
            MAX_RATE_LIMIT_CAPACITY,
        )?,
        callback_refill_per_min: validate_rate_limit_value(
            "callback_refill_per_min",
            raw.callback_refill_per_min,
            MAX_RATE_LIMIT_REFILL_PER_MIN,
        )?,
        emergency_capacity: validate_rate_limit_value(
            "emergency_capacity",
            raw.emergency_capacity,
            MAX_RATE_LIMIT_CAPACITY,
        )?,
        emergency_refill_per_min: validate_rate_limit_value(
            "emergency_refill_per_min",
            raw.emergency_refill_per_min,
            MAX_RATE_LIMIT_REFILL_PER_MIN,
        )?,
    })
}

fn validate_rate_limit_value(field: &str, value: i64, maximum: u32) -> Result<u32, ConfigError> {
    if !(1..=i64::from(maximum)).contains(&value) {
        return Err(invalid(format!(
            "`rate_limits.{field}` must be between 1 and {maximum}"
        )));
    }
    u32::try_from(value).map_err(|_| {
        invalid(format!(
            "`rate_limits.{field}` must be between 1 and {maximum}"
        ))
    })
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields, default)]
struct RawVoice {
    transcription_model: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, default)]
struct RawBridge {
    mirror_poll_ms: i64,
    max_concurrent_mirrors: i64,
    instance_label: String,
}

impl Default for RawBridge {
    fn default() -> Self {
        let defaults = BridgeConfig::default();
        Self {
            mirror_poll_ms: i64::try_from(defaults.mirror_poll_ms).unwrap_or(i64::MAX),
            max_concurrent_mirrors: i64::from(defaults.max_concurrent_mirrors),
            instance_label: defaults.instance_label,
        }
    }
}

fn validate_bridge(raw: RawBridge) -> Result<BridgeConfig, ConfigError> {
    if !(i64::try_from(MIN_MIRROR_POLL_MS).unwrap_or(i64::MIN)
        ..=i64::try_from(MAX_MIRROR_POLL_MS).unwrap_or(i64::MAX))
        .contains(&raw.mirror_poll_ms)
    {
        return Err(invalid(format!(
            "`bridge.mirror_poll_ms` must be between {MIN_MIRROR_POLL_MS} and {MAX_MIRROR_POLL_MS}"
        )));
    }
    let mirror_poll_ms = u64::try_from(raw.mirror_poll_ms).map_err(|_| {
        invalid(format!(
            "`bridge.mirror_poll_ms` must be between {MIN_MIRROR_POLL_MS} and {MAX_MIRROR_POLL_MS}"
        ))
    })?;
    if !(i64::from(MIN_MAX_CONCURRENT_MIRRORS)..=i64::from(MAX_MAX_CONCURRENT_MIRRORS))
        .contains(&raw.max_concurrent_mirrors)
    {
        return Err(invalid(format!(
            "`bridge.max_concurrent_mirrors` must be between {MIN_MAX_CONCURRENT_MIRRORS} and {MAX_MAX_CONCURRENT_MIRRORS}"
        )));
    }
    let max_concurrent_mirrors = u32::try_from(raw.max_concurrent_mirrors).map_err(|_| {
        invalid(format!(
            "`bridge.max_concurrent_mirrors` must be between {MIN_MAX_CONCURRENT_MIRRORS} and {MAX_MAX_CONCURRENT_MIRRORS}"
        ))
    })?;
    if !is_valid_instance_label(&raw.instance_label) {
        return Err(invalid(format!(
            "`bridge.instance_label` must be 1-{MAX_INSTANCE_LABEL_CHARS} ASCII characters using only letters, digits, '.', '_', or '-'"
        )));
    }
    Ok(BridgeConfig {
        mirror_poll_ms,
        max_concurrent_mirrors,
        instance_label: raw.instance_label,
    })
}

fn validate_voice(raw: RawVoice) -> Result<VoiceConfig, ConfigError> {
    let transcription_model = match raw.transcription_model {
        None => None,
        Some(value) if value.is_empty() => None,
        Some(value) => {
            if split_model_arg(&value).is_none() {
                return Err(invalid(
                    "`voice.transcription_model` must be a valid `provider/model` reference without a variant",
                ));
            }
            Some(value)
        }
    };
    Ok(VoiceConfig {
        transcription_model,
    })
}

fn invalid(message: impl Into<String>) -> ConfigError {
    ConfigError::Validation {
        message: message.into(),
    }
}

/// Formats a TOML error with line and column only.
///
/// `toml::de::Error`'s own `Display` includes the offending source line, which
/// could echo accidental credentials or paths from the configuration file.
/// Keeping only the parser message and position keeps logs free of config
/// contents.
fn sanitize_toml_error(input: &str, error: &toml::de::Error) -> String {
    let message = sanitize_toml_message(error.message());
    let Some(span) = error.span() else {
        return message;
    };

    let bytes = input.as_bytes();
    let start = span.start.min(bytes.len());
    let prefix = &bytes[..start];
    let line = prefix.iter().filter(|&&byte| byte == b'\n').count() + 1;
    let line_start = prefix
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(0, |index| index + 1);
    let column = input
        .get(line_start..start)
        .map_or(1, |text| text.chars().count() + 1);

    format!("{message} (line {line}, column {column})")
}

/// Strips raw configuration values/keys from serde/TOML error messages while
/// keeping the error category and expected type.
fn sanitize_toml_message(message: &str) -> String {
    for (prefix, label) in [
        ("invalid type:", "invalid type"),
        ("invalid value:", "invalid value"),
        ("invalid length", "invalid length"),
    ] {
        if message.starts_with(prefix) {
            if let Some((_, expected)) = message.split_once(", expected ") {
                return format!("{label}, expected {expected}");
            }
            return label.to_owned();
        }
    }
    if message.starts_with("unknown field") {
        return "unknown field".to_owned();
    }
    if message.starts_with("duplicate field") {
        return "duplicate field".to_owned();
    }
    message.to_owned()
}

fn validate_allowed_user_ids(ids: Vec<u64>) -> Result<Vec<u64>, ConfigError> {
    if ids.is_empty() {
        return Err(invalid(
            "`telegram.allowed_user_ids` must contain at least one numeric user ID",
        ));
    }
    if ids.contains(&0) {
        return Err(invalid(
            "`telegram.allowed_user_ids` entries must be positive numeric user IDs",
        ));
    }

    let mut seen = BTreeSet::new();
    for id in &ids {
        if !seen.insert(*id) {
            return Err(invalid(
                "`telegram.allowed_user_ids` must not contain duplicate user IDs",
            ));
        }
    }

    Ok(ids)
}

fn validate_url(raw: &str) -> Result<Url, ConfigError> {
    let url = Url::parse(raw)
        .map_err(|_| invalid("`opencode.url` must be a valid absolute http or https URL"))?;

    if !matches!(url.scheme(), "http" | "https") {
        return Err(invalid("`opencode.url` must use the http or https scheme"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(invalid(
            "`opencode.url` must not contain embedded credentials",
        ));
    }
    if url.query().is_some() || url.fragment().is_some() {
        return Err(invalid(
            "`opencode.url` must not contain a query string or fragment",
        ));
    }
    if url.path() != "/" {
        return Err(invalid(
            "`opencode.url` must not contain a path; use scheme, host, and optional port only",
        ));
    }

    let host = url
        .host()
        .ok_or_else(|| invalid("`opencode.url` must include a host"))?;
    let is_loopback = match host {
        Host::Domain(domain) => domain.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    };
    if !is_loopback {
        return Err(invalid(
            "`opencode.url` must point to a loopback host (localhost, 127.0.0.0/8, or ::1)",
        ));
    }

    Ok(url)
}

fn validate_projects(
    projects: BTreeMap<String, PathBuf>,
) -> Result<BTreeMap<String, PathBuf>, ConfigError> {
    if projects.is_empty() {
        return Err(invalid(
            "`projects` must contain at least one trusted project directory",
        ));
    }

    for (name, path) in &projects {
        let valid_name = !name.is_empty()
            && name.chars().count() <= MAX_PROJECT_NAME_CHARS
            && !name
                .chars()
                .any(|character| character.is_whitespace() || character.is_control());
        if !valid_name {
            return Err(invalid(format!(
                "`projects` keys must be 1-{MAX_PROJECT_NAME_CHARS} characters without whitespace or control characters"
            )));
        }

        if !path.is_absolute() {
            return Err(invalid(format!(
                "project `{name}` path must be an absolute path"
            )));
        }
        if is_filesystem_root(path) {
            return Err(invalid(format!(
                "project `{name}` path must not be the filesystem root"
            )));
        }

        match fs::metadata(path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => {
                return Err(invalid(format!(
                    "project `{name}` path must be a directory, not a file"
                )));
            }
            Err(_) => {
                return Err(invalid(format!(
                    "project `{name}` path must be an existing directory"
                )));
            }
        }

        match fs::canonicalize(path) {
            Ok(canonical) if is_filesystem_root(&canonical) => {
                return Err(invalid(format!(
                    "project `{name}` path must not resolve to the filesystem root"
                )));
            }
            Ok(_) => {}
            Err(_) => {
                return Err(invalid(format!(
                    "project `{name}` path must be an existing directory"
                )));
            }
        }
    }

    Ok(projects)
}

fn is_filesystem_root(path: &Path) -> bool {
    let mut components = path.components();
    matches!(components.next(), Some(Component::RootDir)) && components.next().is_none()
}

fn validate_timeouts(raw: RawTimeouts) -> Result<TimeoutsConfig, ConfigError> {
    if raw.http_request_secs == 0 {
        return Err(invalid(
            "`timeouts.http_request_secs` must be greater than 0",
        ));
    }
    if raw.confirmation_ttl_secs == 0 {
        return Err(invalid(
            "`timeouts.confirmation_ttl_secs` must be greater than 0",
        ));
    }
    if raw.stale_message_secs == 0 {
        return Err(invalid(
            "`timeouts.stale_message_secs` must be greater than 0",
        ));
    }

    Ok(TimeoutsConfig {
        http_request_secs: raw.http_request_secs,
        confirmation_ttl_secs: raw.confirmation_ttl_secs,
        stale_message_secs: raw.stale_message_secs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const ALLOWED_ID: u64 = 123_456_789;
    const FAKE_PASSWORD: &str = "not-a-real-password";

    fn basic_config(project_dir: &Path, url: &str) -> String {
        let project_path = project_dir
            .to_str()
            .expect("temporary directory path must be UTF-8");
        format!(
            r#"
[telegram]
allowed_user_ids = [{ALLOWED_ID}]

[opencode]
url = "{url}"

[projects]
ghostlink = "{project_path}"
"#
        )
    }

    fn config_with_project(key: &str, path: &str) -> String {
        format!(
            r#"
[telegram]
allowed_user_ids = [{ALLOWED_ID}]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
{key} = "{path}"
"#
        )
    }

    fn parse_error(input: &str) -> String {
        match Config::from_toml_str(input) {
            Ok(_) => panic!("expected configuration to be rejected"),
            Err(error) => error.to_string(),
        }
    }

    fn load_error(path: &Path) -> String {
        match Config::load(path) {
            Ok(_) => panic!("expected configuration load to fail"),
            Err(error) => error.to_string(),
        }
    }

    #[test]
    fn minimal_config_uses_default_timeouts() {
        let dir = tempdir().expect("create tempdir");
        let config = Config::from_toml_str(&basic_config(dir.path(), "http://127.0.0.1:4096"))
            .expect("valid minimal config");

        assert_eq!(config.telegram.allowed_user_ids, vec![ALLOWED_ID]);
        assert_eq!(config.opencode.url.as_str(), "http://127.0.0.1:4096/");
        assert_eq!(config.opencode.url.path(), "/");
        assert_eq!(
            config.projects.get("ghostlink"),
            Some(&dir.path().to_path_buf())
        );
        assert_eq!(config.timeouts, TimeoutsConfig::default());
        assert_eq!(config.timeouts.http_request_secs, DEFAULT_HTTP_REQUEST_SECS);
        assert_eq!(
            config.timeouts.confirmation_ttl_secs,
            DEFAULT_CONFIRMATION_TTL_SECS
        );
        assert_eq!(
            config.timeouts.stale_message_secs,
            DEFAULT_STALE_MESSAGE_SECS
        );
        assert_eq!(config.timeouts.http_request_secs, 15);
        assert_eq!(config.timeouts.confirmation_ttl_secs, 300);
        assert_eq!(config.timeouts.stale_message_secs, 300);
    }

    #[test]
    fn debug_output_redacts_allowlist_ids_and_project_paths() {
        let dir = tempdir().expect("create tempdir");
        let config = Config::from_toml_str(&basic_config(dir.path(), "http://127.0.0.1:4096"))
            .expect("valid config");

        let rendered = format!("{config:?}");

        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(!rendered.contains(&ALLOWED_ID.to_string()), "{rendered}");
        assert!(
            !rendered.contains(&dir.path().display().to_string()),
            "{rendered}"
        );
        assert!(!rendered.contains("ghostlink"), "{rendered}");
    }

    #[test]
    fn parses_all_timeout_fields() {
        let dir = tempdir().expect("create tempdir");
        let input = format!(
            "{}\n[timeouts]\nhttp_request_secs = 11\nconfirmation_ttl_secs = 22\nstale_message_secs = 33\n",
            basic_config(dir.path(), "http://127.0.0.1:4096")
        );
        let config = Config::from_toml_str(&input).expect("valid config with timeouts");

        assert_eq!(config.timeouts.http_request_secs, 11);
        assert_eq!(config.timeouts.confirmation_ttl_secs, 22);
        assert_eq!(config.timeouts.stale_message_secs, 33);
    }

    #[test]
    fn partial_timeouts_use_defaults_for_omitted_fields() {
        let dir = tempdir().expect("create tempdir");
        let input = format!(
            "{}\n[timeouts]\nconfirmation_ttl_secs = 45\n",
            basic_config(dir.path(), "http://127.0.0.1:4096")
        );
        let config = Config::from_toml_str(&input).expect("valid config with partial timeouts");

        assert_eq!(config.timeouts.http_request_secs, 15);
        assert_eq!(config.timeouts.confirmation_ttl_secs, 45);
        assert_eq!(config.timeouts.stale_message_secs, 300);
    }

    #[test]
    fn rejects_unknown_fields() {
        let dir = tempdir().expect("create tempdir");

        let root_typo = format!(
            "unknown_root = true\n{}",
            basic_config(dir.path(), "http://127.0.0.1:4096")
        );
        let error = parse_error(&root_typo);
        assert!(error.contains("unknown field"), "{error}");

        let section_typo = format!(
            "{}\n[timeouts]\nunknown_timeout = 1\n",
            basic_config(dir.path(), "http://127.0.0.1:4096")
        );
        let error = parse_error(&section_typo);
        assert!(error.contains("unknown field"), "{error}");

        let nested_typo = format!(
            r#"
[telegram]
allowed_user_ids = [{ALLOWED_ID}]
extra = true

[opencode]
url = "http://127.0.0.1:4096"

[projects]
ghostlink = "{}"
"#,
            dir.path().display()
        );
        let error = parse_error(&nested_typo);
        assert!(error.contains("unknown field"), "{error}");
    }

    #[test]
    fn rejects_missing_required_sections_and_fields() {
        let dir = tempdir().expect("create tempdir");
        let project_path = dir.path().display();

        let cases = [
            format!(
                "[opencode]\nurl = \"http://127.0.0.1:4096\"\n\n[projects]\nghostlink = \"{project_path}\"\n"
            ),
            format!(
                "[telegram]\n\n[opencode]\nurl = \"http://127.0.0.1:4096\"\n\n[projects]\nghostlink = \"{project_path}\"\n"
            ),
            format!(
                "[telegram]\nallowed_user_ids = [{ALLOWED_ID}]\n\n[projects]\nghostlink = \"{project_path}\"\n"
            ),
            format!(
                "[telegram]\nallowed_user_ids = [{ALLOWED_ID}]\n\n[opencode]\n\n[projects]\nghostlink = \"{project_path}\"\n"
            ),
            format!(
                "[telegram]\nallowed_user_ids = [{ALLOWED_ID}]\n\n[opencode]\nurl = \"http://127.0.0.1:4096\"\n"
            ),
        ];

        for input in cases {
            let error = parse_error(&input);
            assert!(error.contains("missing field"), "{error}");
        }
    }

    #[test]
    fn rejects_empty_allowlist() {
        let dir = tempdir().expect("create tempdir");
        let input = basic_config(dir.path(), "http://127.0.0.1:4096").replace(
            &format!("allowed_user_ids = [{ALLOWED_ID}]"),
            "allowed_user_ids = []",
        );
        let error = parse_error(&input);
        assert!(error.contains("allowed_user_ids"), "{error}");
        assert!(error.contains("at least one"), "{error}");
    }

    #[test]
    fn rejects_zero_allowlist_id() {
        let dir = tempdir().expect("create tempdir");
        let input = basic_config(dir.path(), "http://127.0.0.1:4096").replace(
            &format!("allowed_user_ids = [{ALLOWED_ID}]"),
            "allowed_user_ids = [0]",
        );
        let error = parse_error(&input);
        assert!(error.contains("allowed_user_ids"), "{error}");
        assert!(error.contains("positive"), "{error}");
    }

    #[test]
    fn rejects_duplicate_allowlist_ids_without_echoing_them() {
        let dir = tempdir().expect("create tempdir");
        let input = basic_config(dir.path(), "http://127.0.0.1:4096").replace(
            &format!("allowed_user_ids = [{ALLOWED_ID}]"),
            &format!("allowed_user_ids = [{ALLOWED_ID}, {ALLOWED_ID}]"),
        );
        let error = parse_error(&input);
        assert!(error.contains("duplicate"), "{error}");
        assert!(!error.contains(&ALLOWED_ID.to_string()), "{error}");
    }

    #[test]
    fn accepts_loopback_url_variants() {
        let dir = tempdir().expect("create tempdir");
        let cases = [
            ("http://127.0.0.1:4096", "http://127.0.0.1:4096/"),
            ("http://127.0.0.2:4096", "http://127.0.0.2:4096/"),
            ("http://localhost:4096", "http://localhost:4096/"),
            ("https://localhost:8443/", "https://localhost:8443/"),
            ("http://[::1]:4096", "http://[::1]:4096/"),
            ("http://LOCALHOST:4096", "http://localhost:4096/"),
        ];

        for (url, expected) in cases {
            let config = Config::from_toml_str(&basic_config(dir.path(), url))
                .unwrap_or_else(|error| panic!("{url} should be accepted: {error}"));
            assert_eq!(config.opencode.url.as_str(), expected);
            assert_eq!(config.opencode.url.path(), "/");
        }
    }

    #[test]
    fn rejects_non_loopback_urls() {
        let dir = tempdir().expect("create tempdir");
        let cases = [
            "http://example.com:4096",
            "http://192.168.1.20:4096",
            "http://10.0.0.5:4096",
            "http://0.0.0.0:4096",
            "http://[2001:db8::1]:4096",
            "http://127.0.0.1.example.com:4096",
        ];

        for url in cases {
            let error = parse_error(&basic_config(dir.path(), url));
            assert!(error.contains("loopback"), "{url}: {error}");
        }
    }

    #[test]
    fn rejects_url_credentials_without_leaking_them() {
        let dir = tempdir().expect("create tempdir");
        let url = format!("http://operator:{FAKE_PASSWORD}@127.0.0.1:4096");
        let error = parse_error(&basic_config(dir.path(), &url));

        assert!(error.contains("credentials"), "{error}");
        assert!(!error.contains(FAKE_PASSWORD), "{error}");
        assert!(!error.contains("operator:"), "{error}");
        assert!(!error.contains(&url), "{error}");

        let username_only = "http://operator@127.0.0.1:4096";
        let error = parse_error(&basic_config(dir.path(), username_only));
        assert!(error.contains("credentials"), "{error}");
        assert!(!error.contains("operator"), "{error}");
    }

    #[test]
    fn rejects_invalid_urls_without_echoing_input() {
        let dir = tempdir().expect("create tempdir");
        let cases = [
            ("ftp://127.0.0.1:4096", "http or https"),
            ("http://127.0.0.1:4096/api", "path"),
            (
                "http://127.0.0.1:4096/?token=not-a-real-token",
                "query string or fragment",
            ),
            (
                "http://127.0.0.1:4096/#not-a-real-fragment",
                "query string or fragment",
            ),
            ("not a url", "valid absolute"),
            ("", "valid absolute"),
        ];

        for (url, expected_fragment) in cases {
            let error = parse_error(&basic_config(dir.path(), url));
            assert!(error.contains(expected_fragment), "{url}: {error}");
            assert!(!error.contains("not-a-real-token"), "{error}");
            assert!(!error.contains("not-a-real-fragment"), "{error}");
        }
    }

    #[test]
    fn rejects_empty_projects() {
        let input = format!(
            r#"
[telegram]
allowed_user_ids = [{ALLOWED_ID}]

[opencode]
url = "http://127.0.0.1:4096"

[projects]
"#
        );
        let error = parse_error(&input);
        assert!(error.contains("projects"), "{error}");
        assert!(error.contains("at least one"), "{error}");
    }

    #[test]
    fn rejects_invalid_project_names() {
        let dir = tempdir().expect("create tempdir");
        let project_path = dir.path().display();
        let long_name = "a".repeat(MAX_PROJECT_NAME_CHARS + 1);
        let cases = [
            "\"\"".to_owned(),
            "\"bad name\"".to_owned(),
            "\"bad\\tname\"".to_owned(),
            format!("\"{long_name}\""),
        ];

        for key in cases {
            let input = config_with_project(&key, &project_path.to_string());
            let error = parse_error(&input);
            assert!(error.contains("projects"), "{key}: {error}");
            assert!(error.contains("keys"), "{key}: {error}");
        }
    }

    #[test]
    fn accepts_project_name_at_max_length() {
        let dir = tempdir().expect("create tempdir");
        let name = "a".repeat(MAX_PROJECT_NAME_CHARS);
        let input = config_with_project(&name, &dir.path().display().to_string());
        let config = Config::from_toml_str(&input).expect("64-character project name is valid");
        assert!(config.projects.contains_key(&name));
    }

    #[test]
    fn rejects_relative_project_path() {
        let input = config_with_project("ghostlink", "relative/project");
        let error = parse_error(&input);
        assert!(error.contains("absolute"), "{error}");
    }

    #[test]
    fn rejects_nonexistent_project_path_without_echoing_it() {
        let dir = tempdir().expect("create tempdir");
        let missing = dir.path().join("does-not-exist");
        let missing_text = missing.display().to_string();
        let input = config_with_project("ghostlink", &missing_text);

        let error = parse_error(&input);
        assert!(error.contains("existing directory"), "{error}");
        assert!(!error.contains(&missing_text), "{error}");
    }

    #[test]
    fn rejects_file_project_path_without_echoing_it() {
        let dir = tempdir().expect("create tempdir");
        let file_path = dir.path().join("not-a-directory.txt");
        fs::write(&file_path, "placeholder").expect("create test file");
        let file_text = file_path.display().to_string();
        let input = config_with_project("ghostlink", &file_text);

        let error = parse_error(&input);
        assert!(error.contains("not a file"), "{error}");
        assert!(!error.contains(&file_text), "{error}");
    }

    #[test]
    fn rejects_filesystem_root_project_path() {
        let input = config_with_project("ghostlink", "/");
        let error = parse_error(&input);
        assert!(error.contains("filesystem root"), "{error}");
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_to_filesystem_root() {
        let dir = tempdir().expect("create tempdir");
        let link = dir.path().join("root-link");
        std::os::unix::fs::symlink("/", &link).expect("create symlink");
        let input = config_with_project("ghostlink", &link.display().to_string());

        let error = parse_error(&input);
        assert!(error.contains("filesystem root"), "{error}");
    }

    #[test]
    fn rejects_zero_timeout_values() {
        let dir = tempdir().expect("create tempdir");
        let fields = [
            "http_request_secs",
            "confirmation_ttl_secs",
            "stale_message_secs",
        ];

        for field in fields {
            let input = format!(
                "{}\n[timeouts]\n{field} = 0\n",
                basic_config(dir.path(), "http://127.0.0.1:4096")
            );
            let error = parse_error(&input);
            assert!(error.contains(field), "{error}");
            assert!(error.contains("greater than 0"), "{error}");
        }
    }

    #[test]
    fn parses_error_is_readable_without_echoing_source_line() {
        let input = format!("[opencode]\nurl = \"http://operator:{FAKE_PASSWORD}@127.0.0.1:4096\n");
        let error = parse_error(&input);
        assert!(error.contains("invalid TOML configuration"), "{error}");
        assert!(error.contains("line"), "{error}");
        assert!(error.contains("column"), "{error}");
        assert!(!error.contains(FAKE_PASSWORD), "{error}");
    }

    #[test]
    fn load_reads_valid_file() {
        let dir = tempdir().expect("create tempdir");
        let project_dir = dir.path().join("project");
        fs::create_dir(&project_dir).expect("create project directory");
        let config_path = dir.path().join("ghost-link.toml");
        fs::write(
            &config_path,
            basic_config(&project_dir, "http://127.0.0.1:4096"),
        )
        .expect("write config file");

        let config = Config::load(&config_path).expect("load valid config");
        assert_eq!(config.telegram.allowed_user_ids, vec![ALLOWED_ID]);
        assert_eq!(config.projects.get("ghostlink"), Some(&project_dir));
    }

    #[test]
    fn load_includes_file_path_for_validation_errors_without_secrets() {
        let dir = tempdir().expect("create tempdir");
        let project_dir = dir.path().join("project");
        fs::create_dir(&project_dir).expect("create project directory");
        let config_path = dir.path().join("ghost-link.toml");
        let url = format!("http://operator:{FAKE_PASSWORD}@127.0.0.1:4096");
        fs::write(&config_path, basic_config(&project_dir, &url)).expect("write invalid config");

        let error = load_error(&config_path);
        assert!(
            error.contains(&config_path.display().to_string()),
            "{error}"
        );
        assert!(error.contains("credentials"), "{error}");
        assert!(!error.contains(FAKE_PASSWORD), "{error}");
    }

    #[test]
    fn load_includes_file_path_for_parse_errors() {
        let dir = tempdir().expect("create tempdir");
        let config_path = dir.path().join("broken.toml");
        fs::write(&config_path, "[telegram\n").expect("write broken config");

        let error = load_error(&config_path);
        assert!(
            error.contains(&config_path.display().to_string()),
            "{error}"
        );
        assert!(error.contains("invalid TOML configuration"), "{error}");
    }

    #[test]
    fn load_includes_file_path_for_io_errors() {
        let dir = tempdir().expect("create tempdir");
        let missing = dir.path().join("missing.toml");

        let error = load_error(&missing);
        assert!(error.contains(&missing.display().to_string()), "{error}");
        assert!(error.contains("failed to read"), "{error}");
    }

    #[test]
    fn voice_config_is_disabled_by_default_and_accepts_empty_or_valid_model() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");
        let config = Config::from_toml_str(&base).expect("valid config");
        assert_eq!(config.voice.transcription_model, None);

        let empty = format!("{base}\n[voice]\ntranscription_model = \"\"\n");
        let config = Config::from_toml_str(&empty).expect("empty voice model disables voice");
        assert_eq!(config.voice.transcription_model, None);

        let enabled =
            format!("{base}\n[voice]\ntranscription_model = \"opencode-go/mimo-v2.6-flash\"\n");
        let config = Config::from_toml_str(&enabled).expect("valid voice model");
        assert_eq!(
            config.voice.transcription_model.as_deref(),
            Some("opencode-go/mimo-v2.6-flash")
        );
        let debug = format!("{config:?}");
        assert!(!debug.contains("mimo-v2.6-flash"), "{debug}");
        assert!(debug.contains("voice_enabled: true"), "{debug}");

        let section_only = format!("{base}\n[voice]\n");
        let config = Config::from_toml_str(&section_only).expect("empty voice section disables");
        assert_eq!(config.voice.transcription_model, None);
    }

    #[test]
    fn voice_config_rejects_invalid_model_and_unknown_fields_without_echoing_values() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");
        let bad_values = [
            "provider",
            "/model",
            "provider/",
            "provider/model#variant",
            "provider/model trailing",
            " provider/model",
            "provider /model",
            "provider/model\nnext",
            "provider\tmodel",
            "provider/../model",
            "provider/model/..",
            "provider/model//x",
            "http://provider/model",
            "https://provider/model",
            "http://127.0.0.1/model",
            "provider\\model",
            "provider/model?x=1",
            "provider/model\u{0000}",
        ];
        for bad in bad_values {
            let escaped = bad
                .replace('\\', "\\\\")
                .replace('\n', "\\n")
                .replace('\t', "\\t")
                .replace('\u{0000}', "\\u0000");
            let input = format!("{base}\n[voice]\ntranscription_model = \"{escaped}\"\n");
            let error = parse_error(&input);
            assert!(
                error.contains("voice.transcription_model") || error.contains("invalid TOML"),
                "{bad:?}: {error}"
            );
            if error.starts_with("invalid configuration") {
                assert_eq!(
                    error,
                    "invalid configuration: `voice.transcription_model` must be a valid `provider/model` reference without a variant",
                    "{bad:?}: {error}"
                );
            } else {
                assert!(
                    error.contains("invalid TOML configuration"),
                    "{bad:?}: {error}"
                );
                assert!(
                    !error.contains("provider/model trailing"),
                    "{bad:?}: {error}"
                );
            }
        }

        let unknown_field = format!("{base}\n[voice]\nunknown_voice = true\n");
        let error = parse_error(&unknown_field);
        assert!(error.contains("unknown field"), "{error}");

        let wrong_type = format!("{base}\n[voice]\ntranscription_model = 42\n");
        let error = parse_error(&wrong_type);
        assert!(error.contains("invalid TOML"), "{error}");
    }

    #[test]
    fn rate_limits_default_to_enabled_documented_limits() {
        let dir = tempdir().expect("create tempdir");
        let config = Config::from_toml_str(&basic_config(dir.path(), "http://127.0.0.1:4096"))
            .expect("valid minimal config");

        assert_eq!(config.rate_limits, RateLimitsConfig::default());
        assert!(config.rate_limits.enabled);
        assert_eq!(config.rate_limits.message_capacity, 20);
        assert_eq!(config.rate_limits.message_refill_per_min, 30);
        assert_eq!(config.rate_limits.callback_capacity, 12);
        assert_eq!(config.rate_limits.callback_refill_per_min, 12);
        assert_eq!(config.rate_limits.emergency_capacity, 5);
        assert_eq!(config.rate_limits.emergency_refill_per_min, 5);
    }

    #[test]
    fn rate_limits_parse_overrides_and_partial_section_defaults() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");
        let input = format!(
            "{base}\n[rate_limits]\nenabled = false\nmessage_capacity = 7\ncallback_refill_per_min = 99\nemergency_capacity = 1000\n"
        );
        let config = Config::from_toml_str(&input).expect("valid rate limits");

        assert!(!config.rate_limits.enabled);
        assert_eq!(config.rate_limits.message_capacity, 7);
        assert_eq!(config.rate_limits.message_refill_per_min, 30);
        assert_eq!(config.rate_limits.callback_capacity, 12);
        assert_eq!(config.rate_limits.callback_refill_per_min, 99);
        assert_eq!(config.rate_limits.emergency_capacity, 1000);
        assert_eq!(config.rate_limits.emergency_refill_per_min, 5);

        let empty_section = format!("{base}\n[rate_limits]\n");
        let config = Config::from_toml_str(&empty_section).expect("empty section defaults");
        assert_eq!(config.rate_limits, RateLimitsConfig::default());

        let maximums = format!(
            "{base}\n[rate_limits]\nmessage_capacity = 1000\nmessage_refill_per_min = 10000\ncallback_capacity = 1000\ncallback_refill_per_min = 10000\nemergency_capacity = 1000\nemergency_refill_per_min = 10000\n"
        );
        let config = Config::from_toml_str(&maximums).expect("maximum values accepted");
        assert_eq!(config.rate_limits.message_refill_per_min, 10_000);
        assert_eq!(config.rate_limits.callback_capacity, 1000);
        assert_eq!(config.rate_limits.emergency_refill_per_min, 10_000);
    }

    #[test]
    fn rate_limits_reject_out_of_range_values_without_echoing_them() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");
        let fields = [
            ("message_capacity", MAX_RATE_LIMIT_CAPACITY),
            ("message_refill_per_min", MAX_RATE_LIMIT_REFILL_PER_MIN),
            ("callback_capacity", MAX_RATE_LIMIT_CAPACITY),
            ("callback_refill_per_min", MAX_RATE_LIMIT_REFILL_PER_MIN),
            ("emergency_capacity", MAX_RATE_LIMIT_CAPACITY),
            ("emergency_refill_per_min", MAX_RATE_LIMIT_REFILL_PER_MIN),
        ];
        for (field, maximum) in fields {
            for invalid in [0i64, -1, i64::from(maximum) + 1] {
                let input = format!("{base}\n[rate_limits]\n{field} = {invalid}\n");
                let error = parse_error(&input);
                assert!(
                    error.contains(&format!("`rate_limits.{field}`")),
                    "{field}={invalid}: {error}"
                );
                assert!(
                    error.contains(&format!("between 1 and {maximum}")),
                    "{field}={invalid}: {error}"
                );
                if invalid > 0 {
                    let raw = invalid.to_string();
                    assert!(!error.contains(&raw), "{field}={invalid}: {error}");
                } else if invalid < 0 {
                    assert!(!error.contains(&invalid.to_string()), "{error}");
                }
            }
        }
    }

    #[test]
    fn bridge_defaults_and_overrides_are_validated() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");
        let config = Config::from_toml_str(&base).expect("valid minimal config");
        assert_eq!(config.bridge, BridgeConfig::default());
        assert_eq!(config.bridge.mirror_poll_ms, 1000);
        assert_eq!(config.bridge.max_concurrent_mirrors, 4);
        assert_eq!(config.bridge.instance_label, "GhostLink");

        let empty_section = format!("{base}\n[bridge]\n");
        let config = Config::from_toml_str(&empty_section).expect("empty bridge section defaults");
        assert_eq!(config.bridge, BridgeConfig::default());

        let partial = format!("{base}\n[bridge]\nmax_concurrent_mirrors = 9\n");
        let config = Config::from_toml_str(&partial).expect("partial bridge overrides");
        assert_eq!(config.bridge.mirror_poll_ms, 1000);
        assert_eq!(config.bridge.max_concurrent_mirrors, 9);
        assert_eq!(config.bridge.instance_label, "GhostLink");

        let full = format!(
            "{base}\n[bridge]\nmirror_poll_ms = 750\nmax_concurrent_mirrors = 32\ninstance_label = \"Desk-1.example_ok\"\n"
        );
        let config = Config::from_toml_str(&full).expect("boundary bridge overrides");
        assert_eq!(config.bridge.mirror_poll_ms, 750);
        assert_eq!(config.bridge.max_concurrent_mirrors, 32);
        assert_eq!(config.bridge.instance_label, "Desk-1.example_ok");

        let max_poll = format!(
            "{base}\n[bridge]\nmirror_poll_ms = 5000\nmax_concurrent_mirrors = 1\ninstance_label = \"GhostLink\"\n"
        );
        let config = Config::from_toml_str(&max_poll).expect("max poll and min concurrency");
        assert_eq!(config.bridge.mirror_poll_ms, 5000);
        assert_eq!(config.bridge.max_concurrent_mirrors, 1);

        let debug = format!("{config:?}");
        assert!(debug.contains("mirror_poll_ms: 5000"), "{debug}");
        assert!(debug.contains("max_concurrent_mirrors: 1"), "{debug}");
        assert!(debug.contains("instance_label: \"GhostLink\""), "{debug}");
        assert!(!debug.contains(&ALLOWED_ID.to_string()), "{debug}");
        assert!(
            !debug.contains(&dir.path().display().to_string()),
            "{debug}"
        );
    }

    #[test]
    fn bridge_rejects_out_of_range_values_without_echoing_them() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");
        for invalid in [-1i64, 0, 749, 5001, 999999] {
            let input = format!("{base}\n[bridge]\nmirror_poll_ms = {invalid}\n");
            let error = parse_error(&input);
            assert!(
                error.contains("`bridge.mirror_poll_ms` must be between 750 and 5000"),
                "{invalid}: {error}"
            );
            let raw = invalid.to_string();
            if raw != "0" {
                assert!(!error.contains(&raw), "{invalid}: {error}");
            }
        }
        for invalid in [-2i64, 0, 33, 999] {
            let input = format!("{base}\n[bridge]\nmax_concurrent_mirrors = {invalid}\n");
            let error = parse_error(&input);
            assert!(
                error.contains("`bridge.max_concurrent_mirrors` must be between 1 and 32"),
                "{invalid}: {error}"
            );
            let raw = invalid.to_string();
            if raw != "0" {
                assert!(!error.contains(&raw), "{invalid}: {error}");
            }
        }
    }

    #[test]
    fn bridge_rejects_invalid_labels_and_unknown_fields_without_echoing_values() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");
        let long = "a".repeat(MAX_INSTANCE_LABEL_CHARS + 1);
        let invalid_labels = [
            "",
            " ",
            "bad label",
            "bad\nlabel",
            "bad/label",
            "bad:label",
            "bad@host",
            "bad\"label",
            "привет",
            long.as_str(),
        ];
        for label in invalid_labels {
            let escaped = label
                .replace('\\', "\\\\")
                .replace('\n', "\\n")
                .replace('"', "\\\"");
            let input = format!("{base}\n[bridge]\ninstance_label = \"{escaped}\"\n");
            let error = parse_error(&input);
            assert!(
                error.contains("`bridge.instance_label` must be 1-32 ASCII characters"),
                "{label:?}: {error}"
            );
            if !label.trim().is_empty() && label.len() < 64 {
                assert!(!error.contains(label), "{label:?}: {error}");
            }
        }

        let unknown = format!("{base}\n[bridge]\nunknown_bridge_field = \"SECRET_VALUE\"\n");
        let error = parse_error(&unknown);
        assert!(error.contains("unknown field"), "{error}");
        assert!(!error.contains("unknown_bridge_field"), "{error}");
        assert!(!error.contains("SECRET_VALUE"), "{error}");

        let wrong_type = format!("{base}\n[bridge]\ninstance_label = 42\n");
        let error = parse_error(&wrong_type);
        assert!(error.contains("invalid TOML"), "{error}");
        assert!(!error.contains("42"), "{error}");
    }

    #[test]
    fn rate_limits_reject_unknown_fields_and_wrong_types_safely() {
        let dir = tempdir().expect("create tempdir");
        let base = basic_config(dir.path(), "http://127.0.0.1:4096");

        let unknown = format!("{base}\n[rate_limits]\nunknown_secret_field = 987654321\n");
        let error = parse_error(&unknown);
        assert!(error.contains("unknown field"), "{error}");
        assert!(!error.contains("unknown_secret_field"), "{error}");
        assert!(!error.contains("987654321"), "{error}");

        let wrong_type =
            format!("{base}\n[rate_limits]\nenabled = \"SECRET_RATE_LIMIT_TYPE_VALUE\"\n");
        let error = parse_error(&wrong_type);
        assert!(error.contains("invalid TOML"), "{error}");
        assert!(error.contains("invalid type"), "{error}");
        assert!(!error.contains("SECRET_RATE_LIMIT_TYPE_VALUE"), "{error}");

        let wrong_number = format!("{base}\n[rate_limits]\nmessage_capacity = 1.5\n");
        let error = parse_error(&wrong_number);
        assert!(error.contains("invalid TOML"), "{error}");
        assert!(!error.contains("1.5"), "{error}");
    }
}
