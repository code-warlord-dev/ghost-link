//! Credential loading for `ghost-linkd`.
//!
//! Phase 2.1b loads only the Telegram bot token. In production it is delivered
//! by systemd `LoadCredential=` under `$CREDENTIALS_DIRECTORY`; for local
//! development the token may come from `TELEGRAM_BOT_TOKEN`. The OpenCode
//! password remains a later Phase 2.2/2.3 integration. Secret values are
//! wrapped in [`Redacted`] and never included in errors or logs.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ghost_link_core::Redacted;
use thiserror::Error;

/// File name of the Telegram bot token inside `$CREDENTIALS_DIRECTORY`.
pub const TELEGRAM_TOKEN_FILE_NAME: &str = "telegram_bot_token";

/// Errors returned while loading credentials.
///
/// Messages name only the source kind or path, never secret contents.
#[derive(Debug, Error)]
pub enum CredentialError {
    /// The credential file could not be read.
    #[error("Telegram bot token file `{path}` could not be read: {source}")]
    ReadFile {
        /// Credential file path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The credential file was empty after trimming trailing whitespace.
    #[error("Telegram bot token file `{path}` is empty")]
    EmptyFile {
        /// Credential file path.
        path: PathBuf,
    },
    /// The credential contents were not valid UTF-8.
    #[error("Telegram bot token from {origin} is not valid UTF-8")]
    InvalidUtf8 {
        /// Human-readable source kind (`credential file` or `environment`).
        origin: &'static str,
    },
    /// The environment variable was missing or empty.
    #[error("TELEGRAM_BOT_TOKEN environment variable is not set or empty")]
    EmptyEnv,
}

/// Resolves the Telegram bot token from a credential directory or environment.
///
/// If `credentials_dir` is `Some`, the token is read from
/// `<credentials_dir>/telegram_bot_token` and `env_token` is ignored. Otherwise
/// `env_token` (normally `TELEGRAM_BOT_TOKEN`) is used. Only trailing
/// whitespace (including `\r` and `\n`) is trimmed; missing or empty values
/// are rejected.
///
/// # Errors
///
/// Returns [`CredentialError`] when the source is missing, unreadable, not
/// UTF-8, or empty after trimming.
pub fn resolve_telegram_token(
    credentials_dir: Option<&Path>,
    env_token: Option<OsString>,
) -> Result<Redacted<String>, CredentialError> {
    if let Some(dir) = credentials_dir {
        let path = dir.join(TELEGRAM_TOKEN_FILE_NAME);
        let bytes = fs::read(&path).map_err(|source| CredentialError::ReadFile {
            path: path.clone(),
            source,
        })?;
        let contents = String::from_utf8(bytes).map_err(|_| CredentialError::InvalidUtf8 {
            origin: "credential file",
        })?;
        let token = contents.trim_end();
        if token.is_empty() {
            return Err(CredentialError::EmptyFile { path });
        }
        return Ok(Redacted::new(token.to_owned()));
    }

    let Some(value) = env_token else {
        return Err(CredentialError::EmptyEnv);
    };
    let contents = value
        .into_string()
        .map_err(|_| CredentialError::InvalidUtf8 {
            origin: "environment",
        })?;
    let token = contents.trim_end();
    if token.is_empty() {
        return Err(CredentialError::EmptyEnv);
    }
    Ok(Redacted::new(token.to_owned()))
}

/// Loads the Telegram bot token from the current process environment.
///
/// `CREDENTIALS_DIRECTORY` (set by systemd `LoadCredential=`) takes priority
/// over the local-development `TELEGRAM_BOT_TOKEN` fallback.
///
/// # Errors
///
/// Returns [`CredentialError`] when no valid token is available. Error
/// messages never include token contents.
pub fn load_telegram_token() -> Result<Redacted<String>, CredentialError> {
    match env::var_os("CREDENTIALS_DIRECTORY") {
        Some(directory) if !directory.is_empty() => {
            resolve_telegram_token(Some(Path::new(&directory)), None)
        }
        _ => resolve_telegram_token(None, env::var_os("TELEGRAM_BOT_TOKEN")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    const FAKE_TOKEN: &str = "not-a-real-telegram-token";
    const ENV_TOKEN: &str = "not-a-real-env-token";
    const FAKE_TOKEN_FILE: &str = "not-a-real-file-token";

    fn write_token_file(contents: &[u8]) -> (tempfile::TempDir, PathBuf) {
        let dir = tempdir().expect("create tempdir");
        fs::write(dir.path().join(TELEGRAM_TOKEN_FILE_NAME), contents).expect("write token file");
        let path = dir.path().to_path_buf();
        (dir, path)
    }

    #[test]
    fn credential_directory_takes_priority_over_environment() {
        let (_dir, credentials_dir) = write_token_file(format!("{FAKE_TOKEN_FILE}\r\n").as_bytes());

        let token = resolve_telegram_token(Some(&credentials_dir), Some(OsString::from(ENV_TOKEN)))
            .expect("token from credential file");

        assert_eq!(token.expose_secret(), FAKE_TOKEN_FILE);
        assert_eq!(format!("{token}"), "[REDACTED]");
        assert_eq!(format!("{token:?}"), "[REDACTED]");
    }

    #[test]
    fn environment_fallback_trims_trailing_whitespace_only() {
        let token =
            resolve_telegram_token(None, Some(OsString::from(format!("  {ENV_TOKEN} \r\n\t"))))
                .expect("token from environment");
        assert_eq!(token.expose_secret(), &format!("  {ENV_TOKEN}"));

        let plain = resolve_telegram_token(None, Some(OsString::from(FAKE_TOKEN)))
            .expect("plain env token");
        assert_eq!(plain.expose_secret(), FAKE_TOKEN);
    }

    #[test]
    fn missing_credential_file_errors_without_leaking_env_token() {
        let dir = tempdir().expect("create tempdir");
        let error = resolve_telegram_token(Some(dir.path()), Some(OsString::from(ENV_TOKEN)))
            .expect_err("missing credential file must fail");

        let display = format!("{error}");
        let debug = format!("{error:?}");
        assert!(display.contains("could not be read"), "{display}");
        assert!(display.contains("telegram_bot_token"), "{display}");
        for rendered in [&display, &debug] {
            assert!(!rendered.contains(ENV_TOKEN), "{rendered}");
        }
    }

    #[test]
    fn empty_credential_file_is_rejected() {
        for contents in ["", "\n", "\r\n", " \t\r\n"] {
            let (_dir, credentials_dir) = write_token_file(contents.as_bytes());
            let error = resolve_telegram_token(Some(&credentials_dir), None)
                .expect_err("empty credential file must fail");
            assert!(
                matches!(error, CredentialError::EmptyFile { .. }),
                "{error:?}"
            );
            assert!(error.to_string().contains("is empty"), "{error}");
        }
    }

    #[test]
    fn missing_or_empty_environment_token_is_rejected() {
        let missing = resolve_telegram_token(None, None).expect_err("missing env must fail");
        assert!(matches!(missing, CredentialError::EmptyEnv), "{missing:?}");

        for value in ["", "   ", "\r\n"] {
            let empty = resolve_telegram_token(None, Some(OsString::from(value)))
                .expect_err("empty env must fail");
            assert!(matches!(empty, CredentialError::EmptyEnv), "{empty:?}");
        }
        assert!(
            missing.to_string().contains("TELEGRAM_BOT_TOKEN"),
            "{missing}"
        );
    }

    #[test]
    fn invalid_utf8_sources_are_rejected_without_contents() {
        let (_dir, credentials_dir) = write_token_file(&[0xff, 0xfe, 0xfd]);
        let file_error = resolve_telegram_token(Some(&credentials_dir), None)
            .expect_err("invalid UTF-8 file must fail");
        assert!(
            matches!(
                file_error,
                CredentialError::InvalidUtf8 {
                    origin: "credential file"
                }
            ),
            "{file_error:?}"
        );
        assert!(
            file_error.to_string().contains("credential file"),
            "{file_error}"
        );

        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStringExt;
            let env_error =
                resolve_telegram_token(None, Some(OsString::from_vec(vec![0xff, 0xfe])))
                    .expect_err("invalid UTF-8 env must fail");
            assert!(
                matches!(
                    env_error,
                    CredentialError::InvalidUtf8 {
                        origin: "environment"
                    }
                ),
                "{env_error:?}"
            );
        }
    }
}
