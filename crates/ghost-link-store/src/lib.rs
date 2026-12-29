//! SQLite persistence and migrations for GhostLink.
//!
//! Phase 2.1b implements the durable `inbox` table with a small
//! `PRAGMA user_version` migration framework. Later phases add chat state,
//! runs, pending actions, and the outbox. The store is synchronous and opens
//! database files with restrictive `0600` permissions on Unix; the daemon
//! creates the parent state directory with mode `0700`.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghost_link_core::AcceptedUpdate;
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

/// Current SQLite schema version stored in `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 1;

/// How long SQLite waits for a competing writer before returning `SQLITE_BUSY`.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const SCHEMA_V1: &str = r"
CREATE TABLE inbox (
    update_id INTEGER PRIMARY KEY,
    from_id INTEGER NOT NULL,
    chat_id INTEGER NOT NULL,
    message_text TEXT NULL,
    message_date INTEGER NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('received','dispatching','done')),
    received_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
";

/// Durable SQLite store for GhostLink.
pub struct Store {
    conn: Connection,
}

/// Errors returned by the SQLite store.
///
/// Error messages never include message text, prompts, or stored row values.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Creating or opening the database file failed.
    #[error("failed to create or open SQLite database file: {0}")]
    FileOpen(#[source] io::Error),
    /// Restricting database file permissions failed.
    #[error("failed to set SQLite database file permissions: {0}")]
    FilePermissions(#[source] io::Error),
    /// SQLite could not open the database.
    #[error("failed to open SQLite database: {0}")]
    Open(#[source] rusqlite::Error),
    /// Initializing pragmas or applying schema migrations failed.
    #[error("failed to initialize SQLite database: {0}")]
    Initialize(#[source] rusqlite::Error),
    /// The database was created by a newer, unsupported schema version.
    #[error("database schema version {found} is newer than supported version {supported}")]
    UnsupportedSchema {
        /// Schema version found in the database.
        found: i64,
        /// Highest schema version supported by this build.
        supported: i64,
    },
    /// Reading from the inbox failed.
    #[error("failed to read inbox: {0}")]
    Read(#[source] rusqlite::Error),
    /// Writing to the inbox failed.
    #[error("failed to write inbox: {0}")]
    Write(#[source] rusqlite::Error),
    /// The sender ID cannot be represented as a signed SQLite integer.
    #[error("sender ID is out of range for SQLite storage")]
    SenderIdOutOfRange,
    /// A stored row could not be converted into valid domain data.
    #[error("database contains invalid inbox data: {0}")]
    InvalidData(&'static str),
}

/// Lifecycle status of an inbox row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxStatus {
    /// The update was accepted and persisted, but not yet dispatched.
    Received,
    /// Dispatch has started and the outcome is not yet recorded.
    Dispatching,
    /// Dispatch completed successfully.
    Done,
}

/// An inbox row as stored in SQLite.
///
/// The manual [`fmt::Debug`] implementation redacts `text` so message content
/// cannot leak through formatting.
#[derive(Clone, PartialEq, Eq)]
pub struct InboxEntry {
    /// Telegram update identifier (unique primary key).
    pub update_id: i64,
    /// Numeric Telegram sender identifier confirmed by the allowlist.
    pub from_id: u64,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Admitted message text, when present.
    pub text: Option<String>,
    /// Telegram `message.date` value as a Unix timestamp.
    pub message_date: i64,
    /// Current dispatch status.
    pub status: InboxStatus,
    /// Unix timestamp (seconds) when the row was inserted.
    pub received_at: i64,
    /// Unix timestamp (seconds) when the row was last updated.
    pub updated_at: i64,
}

impl fmt::Debug for InboxEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("InboxEntry")
            .field("update_id", &self.update_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("message_date", &self.message_date)
            .field("status", &self.status)
            .field("received_at", &self.received_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// A new inbox row to persist.
///
/// The manual [`fmt::Debug`] implementation redacts `text` so message content
/// cannot leak through formatting.
#[derive(Clone, PartialEq, Eq)]
pub struct NewInboxEntry {
    /// Telegram update identifier.
    pub update_id: i64,
    /// Numeric Telegram sender identifier confirmed by the allowlist.
    pub from_id: u64,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Admitted message text, when present.
    pub text: Option<String>,
    /// Telegram `message.date` value as a Unix timestamp.
    pub message_date: i64,
    /// Unix timestamp (seconds) when the update was received.
    pub received_at: i64,
}

impl NewInboxEntry {
    /// Builds a new inbox row from an admitted update.
    ///
    /// `received_at` is a Unix timestamp in seconds supplied by the caller.
    pub fn from_accepted(accepted: &AcceptedUpdate, received_at: i64) -> Self {
        Self {
            update_id: accepted.update_id(),
            from_id: accepted.from_id(),
            chat_id: accepted.chat_id(),
            text: accepted.text().map(str::to_owned),
            message_date: accepted.message_date(),
            received_at,
        }
    }
}

impl fmt::Debug for NewInboxEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewInboxEntry")
            .field("update_id", &self.update_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("message_date", &self.message_date)
            .field("received_at", &self.received_at)
            .finish()
    }
}

impl Store {
    /// Opens or creates a file-backed SQLite database.
    ///
    /// The database file is created when absent and restricted to mode `0600`
    /// on Unix. The parent directory is not created or modified; the daemon
    /// owns the `0700` state directory.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the file cannot be opened, permissions cannot
    /// be restricted, pragmas or migrations fail, or the database schema
    /// version is newer than [`SCHEMA_VERSION`].
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        create_database_file(path)?;
        let conn = Connection::open(path).map_err(StoreError::Open)?;
        Self::from_connection(conn)
    }

    /// Opens a new in-memory SQLite database with the current schema.
    ///
    /// Intended for tests and short-lived tools; nothing is persisted.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if pragmas or migrations fail.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory().map_err(StoreError::Open)?;
        Self::from_connection(conn)
    }

    fn from_connection(conn: Connection) -> Result<Self, StoreError> {
        let mut store = Self { conn };
        store.initialize()?;
        Ok(store)
    }

    fn initialize(&mut self) -> Result<(), StoreError> {
        self.conn
            .busy_timeout(BUSY_TIMEOUT)
            .map_err(StoreError::Initialize)?;
        self.conn
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(StoreError::Initialize)?;

        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(StoreError::Initialize)?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::UnsupportedSchema {
                found: version,
                supported: SCHEMA_VERSION,
            });
        }

        if version < SCHEMA_VERSION {
            let transaction = self.conn.transaction().map_err(StoreError::Initialize)?;
            if version < 1 {
                transaction
                    .execute_batch(SCHEMA_V1)
                    .map_err(StoreError::Initialize)?;
            }
            transaction
                .pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(StoreError::Initialize)?;
            transaction.commit().map_err(StoreError::Initialize)?;
        }

        Ok(())
    }

    /// Inserts an accepted update into the inbox if its `update_id` is new.
    ///
    /// Returns `true` when a row was inserted and `false` when a row with the
    /// same `update_id` already exists. Existing rows are never modified,
    /// including their status and timestamps.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the sender ID does not fit SQLite's signed
    /// integer range or the insert fails.
    pub fn insert_received(&self, entry: &NewInboxEntry) -> Result<bool, StoreError> {
        let from_id = i64::try_from(entry.from_id).map_err(|_| StoreError::SenderIdOutOfRange)?;
        let changed = self
            .conn
            .execute(
                "INSERT OR IGNORE INTO inbox (
                    update_id,
                    from_id,
                    chat_id,
                    message_text,
                    message_date,
                    status,
                    received_at,
                    updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, 'received', ?6, ?6)",
                params![
                    entry.update_id,
                    from_id,
                    entry.chat_id,
                    entry.text.as_deref(),
                    entry.message_date,
                    entry.received_at,
                ],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Transitions an inbox row from `received` to `dispatching`.
    ///
    /// Returns `true` only when a `received` row was updated; missing rows and
    /// rows already `dispatching` or `done` return `false`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the update statement fails.
    pub fn mark_dispatching(&self, update_id: i64) -> Result<bool, StoreError> {
        let updated_at = unix_now();
        let changed = self
            .conn
            .execute(
                "UPDATE inbox
                 SET status = 'dispatching', updated_at = ?2
                 WHERE update_id = ?1 AND status = 'received'",
                params![update_id, updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Transitions an inbox row from `dispatching` to `done`.
    ///
    /// Returns `true` only when a `dispatching` row was updated; missing rows
    /// and rows in any other status return `false`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the update statement fails.
    pub fn mark_done(&self, update_id: i64) -> Result<bool, StoreError> {
        let updated_at = unix_now();
        let changed = self
            .conn
            .execute(
                "UPDATE inbox
                 SET status = 'done', updated_at = ?2
                 WHERE update_id = ?1 AND status = 'dispatching'",
                params![update_id, updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Returns one inbox row by `update_id`, if present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn get(&self, update_id: i64) -> Result<Option<InboxEntry>, StoreError> {
        let raw = self
            .conn
            .query_row(
                "SELECT update_id, from_id, chat_id, message_text, message_date, status,
                        received_at, updated_at
                 FROM inbox
                 WHERE update_id = ?1",
                [update_id],
                RawInboxRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        raw.map(RawInboxRow::into_entry).transpose()
    }

    /// Returns all inbox rows ordered by ascending `update_id`.
    ///
    /// Useful for tests and future recovery tooling; the daemon does not
    /// automatically replay inbox rows at startup in Phase 2.1b.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn list_all(&self) -> Result<Vec<InboxEntry>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT update_id, from_id, chat_id, message_text, message_date, status,
                        received_at, updated_at
                 FROM inbox
                 ORDER BY update_id ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement.query([]).map_err(StoreError::Read)?;
        let mut entries = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            let raw = RawInboxRow {
                update_id: row.get(0).map_err(StoreError::Read)?,
                from_id: row.get(1).map_err(StoreError::Read)?,
                chat_id: row.get(2).map_err(StoreError::Read)?,
                text: row.get(3).map_err(StoreError::Read)?,
                message_date: row.get(4).map_err(StoreError::Read)?,
                status: row.get(5).map_err(StoreError::Read)?,
                received_at: row.get(6).map_err(StoreError::Read)?,
                updated_at: row.get(7).map_err(StoreError::Read)?,
            };
            entries.push(raw.into_entry()?);
        }
        Ok(entries)
    }
}

struct RawInboxRow {
    update_id: i64,
    from_id: i64,
    chat_id: i64,
    text: Option<String>,
    message_date: i64,
    status: String,
    received_at: i64,
    updated_at: i64,
}

impl RawInboxRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            update_id: row.get(0)?,
            from_id: row.get(1)?,
            chat_id: row.get(2)?,
            text: row.get(3)?,
            message_date: row.get(4)?,
            status: row.get(5)?,
            received_at: row.get(6)?,
            updated_at: row.get(7)?,
        })
    }

    fn into_entry(self) -> Result<InboxEntry, StoreError> {
        let from_id = u64::try_from(self.from_id)
            .map_err(|_| StoreError::InvalidData("negative sender ID"))?;
        let status = match self.status.as_str() {
            "received" => InboxStatus::Received,
            "dispatching" => InboxStatus::Dispatching,
            "done" => InboxStatus::Done,
            _ => return Err(StoreError::InvalidData("unknown status")),
        };
        Ok(InboxEntry {
            update_id: self.update_id,
            from_id,
            chat_id: self.chat_id,
            text: self.text,
            message_date: self.message_date,
            status,
            received_at: self.received_at,
            updated_at: self.updated_at,
        })
    }
}

fn create_database_file(path: &Path) -> Result<(), StoreError> {
    let mut options = OpenOptions::new();
    options.create(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path).map_err(StoreError::FileOpen)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(StoreError::FilePermissions)?;
    }
    #[cfg(not(unix))]
    drop(file);
    Ok(())
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}
