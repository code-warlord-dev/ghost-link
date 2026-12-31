//! Error types for the Telegram Bot API client.

use thiserror::Error;

/// Errors returned by the Telegram Bot API client.
///
/// Formatting an error with `Display` or `Debug` never includes the bot token
/// or the full request URL. Transport errors are sanitized before they are
/// stored.
#[derive(Debug, Error)]
pub enum TelegramError {
    /// A transport or protocol failure occurred while talking to Telegram.
    #[error("Telegram request failed: {0}")]
    Request(String),

    /// Telegram returned an API error object (`ok: false` or a non-2xx HTTP status).
    #[error("Telegram API error {error_code}: {description}")]
    Api {
        /// Numeric Telegram error code, for example `400`, `409`, or `429`.
        error_code: i64,
        /// Human-readable description supplied by Telegram.
        description: String,
        /// Seconds to wait before retrying, when Telegram provides `parameters.retry_after`.
        retry_after: Option<u64>,
    },

    /// Telegram returned a body that is not JSON or does not match the expected shape.
    #[error("invalid Telegram API response: {0}")]
    InvalidResponse(String),

    /// The configured base URL failed validation.
    #[error(
        "invalid Telegram API base URL; use HTTPS (or loopback HTTP for tests) with root path and no credentials, query, or fragment"
    )]
    InvalidBaseUrl,

    /// A caller supplied a request value that violates Telegram limits.
    #[error("invalid Telegram request: {0}")]
    InvalidRequest(String),

    /// A downloaded Telegram file exceeded the configured byte cap.
    #[error("Telegram file exceeds the maximum allowed size")]
    FileTooLarge,
}

impl TelegramError {
    /// Returns Telegram's normalized `retry_after` value, when present.
    pub fn retry_after(&self) -> Option<u64> {
        match self {
            Self::Api { retry_after, .. } => *retry_after,
            _ => None,
        }
    }
}
