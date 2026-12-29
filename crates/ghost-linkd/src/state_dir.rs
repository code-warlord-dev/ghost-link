//! State-directory resolution and preparation for `ghost-linkd`.
//!
//! The daemon keeps its SQLite database and single-instance lock in a
//! service-user-only directory (`0700`). Resolution order: explicit CLI flag
//! (including `GHOSTLINK_STATE_DIR` via clap), systemd `STATE_DIRECTORY`,
//! `XDG_STATE_HOME/ghost-link`, then `$HOME/.local/state/ghost-link`.

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

/// File name of the SQLite database inside the state directory.
pub const DB_FILE_NAME: &str = "ghost-link.db";
/// File name of the single-instance lock inside the state directory.
pub const LOCK_FILE_NAME: &str = "ghost-link.lock";

/// Errors returned while resolving or preparing the state directory.
#[derive(Debug, Error)]
pub enum StateDirError {
    /// No state directory source was configured or available.
    #[error(
        "could not determine state directory; pass --state-dir, set GHOSTLINK_STATE_DIR, or provide STATE_DIRECTORY, XDG_STATE_HOME, or HOME"
    )]
    Unresolved,
    /// An explicit state directory path was empty.
    #[error("state directory path is empty")]
    Empty,
    /// The state directory path exists but is not a directory.
    #[error("state directory path `{path}` is not a directory")]
    NotDirectory {
        /// Path that was expected to be a directory.
        path: PathBuf,
    },
    /// Creating the state directory failed.
    #[error("failed to create state directory `{path}`: {source}")]
    Create {
        /// State directory path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// Restricting the state directory permissions failed.
    #[error("failed to set state directory permissions on `{path}`: {source}")]
    Permissions {
        /// State directory path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
}

/// Resolves the state directory from explicit and environment-provided values.
///
/// This function is pure so tests do not need to mutate process environment
/// variables. `explicit` is the value of `--state-dir`/`GHOSTLINK_STATE_DIR`;
/// the remaining arguments correspond to `STATE_DIRECTORY`, `XDG_STATE_HOME`,
/// and `HOME`.
///
/// # Errors
///
/// Returns [`StateDirError::Empty`] for an explicit empty path or
/// [`StateDirError::Unresolved`] when no source yields a path.
pub fn resolve_state_dir(
    explicit: Option<PathBuf>,
    state_directory: Option<&OsStr>,
    xdg_state_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> Result<PathBuf, StateDirError> {
    if let Some(path) = explicit {
        if path.as_os_str().is_empty() {
            return Err(StateDirError::Empty);
        }
        return Ok(path);
    }

    if let Some(value) = state_directory.and_then(first_non_empty_entry) {
        return Ok(value);
    }

    if let Some(xdg) = xdg_state_home.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(xdg).join("ghost-link"));
    }

    if let Some(home) = home.filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(home)
            .join(".local")
            .join("state")
            .join("ghost-link"));
    }

    Err(StateDirError::Unresolved)
}

/// Resolves the state directory using the current process environment.
///
/// `GHOSTLINK_STATE_DIR` is handled by clap as the environment fallback for
/// `--state-dir`, so `explicit` already contains it when set.
///
/// # Errors
///
/// Returns [`StateDirError`] when no state directory can be determined.
pub fn resolve_state_dir_from_env(explicit: Option<PathBuf>) -> Result<PathBuf, StateDirError> {
    let state_directory = env::var_os("STATE_DIRECTORY");
    let xdg_state_home = env::var_os("XDG_STATE_HOME");
    let home = env::var_os("HOME");
    resolve_state_dir(
        explicit,
        state_directory.as_deref(),
        xdg_state_home.as_deref(),
        home.as_deref(),
    )
}

/// Creates the state directory if needed and enforces mode `0700` on Unix.
///
/// # Errors
///
/// Returns [`StateDirError`] if the path is not a directory, cannot be
/// created, or its permissions cannot be restricted.
pub fn prepare_state_directory(path: &Path) -> Result<(), StateDirError> {
    fs::create_dir_all(path).map_err(|source| StateDirError::Create {
        path: path.to_path_buf(),
        source,
    })?;

    let metadata = fs::metadata(path).map_err(|source| StateDirError::Create {
        path: path.to_path_buf(),
        source,
    })?;
    if !metadata.is_dir() {
        return Err(StateDirError::NotDirectory {
            path: path.to_path_buf(),
        });
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(|source| {
            StateDirError::Permissions {
                path: path.to_path_buf(),
                source,
            }
        })?;
    }

    Ok(())
}

#[cfg(unix)]
fn first_non_empty_entry(value: &OsStr) -> Option<PathBuf> {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    value
        .as_bytes()
        .split(|byte| *byte == b':')
        .find(|entry| !entry.is_empty())
        .map(|entry| PathBuf::from(OsStr::from_bytes(entry)))
}

#[cfg(not(unix))]
fn first_non_empty_entry(value: &OsStr) -> Option<PathBuf> {
    value
        .to_str()
        .and_then(|text| text.split(':').find(|entry| !entry.is_empty()))
        .map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn explicit_path_takes_priority_over_environment_sources() {
        let resolved = resolve_state_dir(
            Some(PathBuf::from("/tmp/explicit-state")),
            Some(OsStr::new("/var/lib/ghostlink")),
            Some(OsStr::new("/home/user/.state")),
            Some(OsStr::new("/home/user")),
        )
        .expect("explicit path resolves");

        assert_eq!(resolved, PathBuf::from("/tmp/explicit-state"));
    }

    #[test]
    fn empty_explicit_path_is_rejected() {
        let error = resolve_state_dir(
            Some(PathBuf::new()),
            Some(OsStr::new("/var/lib/ghostlink")),
            None,
            None,
        )
        .expect_err("empty explicit path must fail");
        assert!(matches!(error, StateDirError::Empty), "{error:?}");
    }

    #[test]
    fn state_directory_uses_first_non_empty_colon_separated_entry() {
        let resolved = resolve_state_dir(
            None,
            Some(OsStr::new(":/var/lib/ghostlink:/var/lib/other")),
            Some(OsStr::new("/home/user/.state")),
            Some(OsStr::new("/home/user")),
        )
        .expect("systemd STATE_DIRECTORY resolves");
        assert_eq!(resolved, PathBuf::from("/var/lib/ghostlink"));

        let single = resolve_state_dir(None, Some(OsStr::new("/var/lib/ghostlink")), None, None)
            .expect("single entry resolves");
        assert_eq!(single, PathBuf::from("/var/lib/ghostlink"));
    }

    #[test]
    fn empty_state_directory_falls_back_to_xdg_then_home() {
        let xdg = resolve_state_dir(
            None,
            Some(OsStr::new("")),
            Some(OsStr::new("/home/user/.local/state")),
            Some(OsStr::new("/home/user")),
        )
        .expect("XDG fallback resolves");
        assert_eq!(xdg, PathBuf::from("/home/user/.local/state/ghost-link"));

        let xdg_with_colons = resolve_state_dir(
            None,
            Some(OsStr::new("::")),
            Some(OsStr::new("/xdg/state")),
            None,
        )
        .expect("XDG fallback after empty STATE_DIRECTORY");
        assert_eq!(xdg_with_colons, PathBuf::from("/xdg/state/ghost-link"));

        let home = resolve_state_dir(
            None,
            None,
            Some(OsStr::new("")),
            Some(OsStr::new("/home/user")),
        )
        .expect("HOME fallback resolves");
        assert_eq!(home, PathBuf::from("/home/user/.local/state/ghost-link"));
    }

    #[test]
    fn missing_all_sources_returns_unresolved() {
        let error = resolve_state_dir(None, None, None, None).expect_err("must fail cleanly");
        assert!(matches!(error, StateDirError::Unresolved), "{error:?}");
        assert!(error.to_string().contains("--state-dir"), "{error}");

        let empty_home = resolve_state_dir(None, None, Some(OsStr::new("")), Some(OsStr::new("")))
            .expect_err("empty values must fail");
        assert!(
            matches!(empty_home, StateDirError::Unresolved),
            "{empty_home:?}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn prepare_creates_missing_directory_with_mode_0700() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().expect("create tempdir");
        let state_dir = dir.path().join("nested").join("ghostlink");

        prepare_state_directory(&state_dir).expect("prepare state directory");

        let metadata = fs::metadata(&state_dir).expect("stat state directory");
        assert!(metadata.is_dir());
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
    }

    #[cfg(unix)]
    #[test]
    fn prepare_tightens_existing_directory_permissions_to_0700() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().expect("create tempdir");
        let state_dir = dir.path().join("state");
        fs::create_dir(&state_dir).expect("create state dir");
        fs::set_permissions(&state_dir, fs::Permissions::from_mode(0o755))
            .expect("loosen permissions");

        prepare_state_directory(&state_dir).expect("prepare state directory");

        let metadata = fs::metadata(&state_dir).expect("stat state directory");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o700);
    }

    #[test]
    fn prepare_rejects_existing_file() {
        let dir = tempdir().expect("create tempdir");
        let file_path = dir.path().join("not-a-directory");
        fs::write(&file_path, "placeholder").expect("create file");

        let error = prepare_state_directory(&file_path).expect_err("file path must be rejected");
        assert!(
            matches!(
                error,
                StateDirError::NotDirectory { .. } | StateDirError::Create { .. }
            ),
            "unexpected error: {error:?}"
        );
    }
}
