//! Single-instance advisory file lock for `ghost-linkd`.
//!
//! Uses BSD `flock(2)` semantics through `fs4`, so two independent opens of
//! the same lock file conflict even inside one process. The lock file is never
//! unlinked to avoid inode races; dropping the guard closes the descriptor and
//! releases the lock.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fs4::{FileExt, TryLockError};
use thiserror::Error;

/// Errors returned while acquiring the single-instance lock.
#[derive(Debug, Error)]
pub enum LockError {
    /// Another daemon instance already holds the lock.
    #[error("another ghost-linkd instance is already running")]
    AlreadyRunning,
    /// The lock file could not be opened or created.
    #[error("failed to open lock file `{path}`: {source}")]
    Open {
        /// Lock file path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The lock file permissions could not be restricted.
    #[error("failed to set lock file permissions on `{path}`: {source}")]
    Permissions {
        /// Lock file path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// The advisory lock could not be acquired due to an I/O error.
    #[error("failed to acquire instance lock `{path}`: {source}")]
    Acquire {
        /// Lock file path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
    /// Diagnostic metadata could not be written to the lock file.
    #[error("failed to write lock file metadata `{path}`: {source}")]
    Write {
        /// Lock file path.
        path: PathBuf,
        /// Underlying I/O error.
        #[source]
        source: io::Error,
    },
}

/// Held single-instance lock. Dropping it releases the OS lock.
pub struct InstanceLock {
    _file: File,
}

impl std::fmt::Debug for InstanceLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("InstanceLock([locked])")
    }
}

impl InstanceLock {
    /// Acquires an exclusive non-blocking advisory lock on `path`.
    ///
    /// The lock file is created with mode `0600` on Unix (or tightened to
    /// `0600` when it already exists). On success the process ID and start
    /// timestamp are written into the file for diagnostics. On drop the file
    /// descriptor is closed, releasing the lock, and the file is left in
    /// place.
    ///
    /// # Errors
    ///
    /// Returns [`LockError::AlreadyRunning`] when another open file descriptor
    /// holds the lock, and other [`LockError`] variants for I/O failures.
    pub fn acquire(path: &Path) -> Result<Self, LockError> {
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(path).map_err(|source| LockError::Open {
            path: path.to_path_buf(),
            source,
        })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|source| LockError::Permissions {
                    path: path.to_path_buf(),
                    source,
                })?;
        }

        match FileExt::try_lock(&file) {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(LockError::AlreadyRunning),
            Err(TryLockError::Error(source)) => {
                return Err(LockError::Acquire {
                    path: path.to_path_buf(),
                    source,
                });
            }
        }

        write_diagnostics(&mut file, path)?;

        Ok(Self { _file: file })
    }
}

fn write_diagnostics(file: &mut File, path: &Path) -> Result<(), LockError> {
    let started_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_secs());
    let contents = format!("pid={}\nstarted_at={started_at}\n", std::process::id());

    file.set_len(0).map_err(|source| LockError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    file.seek(SeekFrom::Start(0))
        .map_err(|source| LockError::Write {
            path: path.to_path_buf(),
            source,
        })?;
    file.write_all(contents.as_bytes())
        .map_err(|source| LockError::Write {
            path: path.to_path_buf(),
            source,
        })?;
    file.flush().map_err(|source| LockError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn acquire_error(path: &Path) -> LockError {
        match InstanceLock::acquire(path) {
            Ok(_) => panic!("expected lock acquisition to fail"),
            Err(error) => error,
        }
    }

    #[test]
    fn second_independent_open_returns_already_running_until_drop() {
        let dir = tempdir().expect("create tempdir");
        let path = dir.path().join("ghost-link.lock");

        let first = InstanceLock::acquire(&path).expect("first acquire succeeds");
        let error = acquire_error(&path);
        assert!(matches!(error, LockError::AlreadyRunning), "{error:?}");
        assert_eq!(
            error.to_string(),
            "another ghost-linkd instance is already running"
        );
        assert!(path.exists(), "lock file must stay in place");

        drop(first);

        let third = InstanceLock::acquire(&path).expect("acquire after drop succeeds");
        drop(third);
        assert!(path.exists(), "lock file must not be unlinked on release");
    }

    #[cfg(unix)]
    #[test]
    fn lock_file_is_restricted_to_0600_and_records_diagnostics() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempdir().expect("create tempdir");
        let path = dir.path().join("ghost-link.lock");
        fs::write(&path, "stale diagnostics that should be replaced").expect("precreate lock file");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))
            .expect("loosen lock file permissions");

        let lock = InstanceLock::acquire(&path).expect("acquire lock");

        let metadata = fs::metadata(&path).expect("stat lock file");
        assert_eq!(metadata.permissions().mode() & 0o777, 0o600);
        let contents = fs::read_to_string(&path).expect("read lock file");
        assert!(
            contents.contains(&format!("pid={}", std::process::id())),
            "{contents}"
        );
        assert!(contents.contains("started_at="), "{contents}");
        assert!(!contents.contains("stale diagnostics"), "{contents}");
        drop(lock);
    }

    #[test]
    fn io_failure_is_distinct_from_lock_contention() {
        let dir = tempdir().expect("create tempdir");
        let missing_parent = dir.path().join("missing").join("ghost-link.lock");

        let error = acquire_error(&missing_parent);
        assert!(matches!(error, LockError::Open { .. }), "{error:?}");
        assert!(!matches!(error, LockError::AlreadyRunning));
    }
}
