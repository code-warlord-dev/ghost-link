//! Error types for the OpenCode HTTP/SSE client.

use thiserror::Error;

/// Errors returned by the OpenCode adapter.
///
/// Formatting never includes the OpenCode password, the Basic auth header, or
/// the request URL. Transport errors are stripped of their URL and scrubbed
/// before they are stored; API error fields are scrubbed as well.
#[derive(Debug, Error)]
pub enum OpencodeError {
    /// The configured base URL failed validation.
    #[error(
        "invalid OpenCode base URL; use a loopback HTTP(S) URL with root path and no credentials, query, or fragment"
    )]
    InvalidBaseUrl,

    /// The configured request timeout was zero.
    #[error("OpenCode request timeout must be greater than zero")]
    InvalidTimeout,

    /// A caller supplied an empty or otherwise unusable request parameter.
    #[error("invalid OpenCode request: {0}")]
    InvalidRequest(String),

    /// A transport or protocol failure occurred while talking to OpenCode.
    #[error("OpenCode request failed: {0}")]
    Transport(String),

    /// OpenCode returned an API error (a non-2xx HTTP status).
    #[error("OpenCode API error (HTTP {status}; tag: {tag:?}; message: {message:?})")]
    Api {
        /// HTTP status code returned by OpenCode.
        status: u16,
        /// OpenCode error tag, for example `UnauthorizedError` or `ConflictError`.
        tag: Option<String>,
        /// Sanitized error message supplied by OpenCode.
        message: Option<String>,
    },

    /// OpenCode returned a response that is not valid JSON or does not match the expected shape.
    #[error("invalid OpenCode response: {0}")]
    InvalidResponse(String),

    /// The server's reported version does not match the pinned contract version.
    #[error("unsupported OpenCode version: expected {expected}, got {actual}")]
    VersionMismatch {
        /// Version required by this adapter.
        expected: String,
        /// Version reported by the server.
        actual: String,
    },
}
