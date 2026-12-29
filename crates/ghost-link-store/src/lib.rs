//! SQLite persistence and migrations for GhostLink.
//!
//! Phase 2.1b added the durable `inbox` table (schema v1). Phase 2.3a adds
//! `chat_state` and `runs` (schema v2) with stepwise in-place migrations that
//! preserve existing inbox rows. Later phases add pending actions and the
//! outbox. The store is synchronous and opens database files with restrictive
//! `0600` permissions on Unix; the daemon creates the parent state directory
//! with mode `0700`.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghost_link_core::{AcceptedUpdate, RunStatus};
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

/// Current SQLite schema version stored in `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 2;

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

const SCHEMA_V2: &str = r"
CREATE TABLE chat_state (
    chat_id INTEGER PRIMARY KEY,
    session_id TEXT NULL,
    updated_at INTEGER NOT NULL
);

CREATE TABLE runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    prompt_message_id TEXT NULL,
    status TEXT NOT NULL CHECK(status IN ('running','awaiting_input','done','failed','aborted')),
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);

CREATE UNIQUE INDEX runs_one_active_per_session
    ON runs(session_id)
    WHERE status IN ('running','awaiting_input');
";

/// Durable SQLite store for GhostLink.
pub struct Store {
    conn: Connection,
}

/// Errors returned by the SQLite store.
///
/// Error messages never include message text or prompts.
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
    /// Reading from the SQLite store failed.
    #[error("failed to read from SQLite store: {0}")]
    Read(#[source] rusqlite::Error),
    /// Writing to the SQLite store failed.
    #[error("failed to write to SQLite store: {0}")]
    Write(#[source] rusqlite::Error),
    /// The sender ID cannot be represented as a signed SQLite integer.
    #[error("sender ID is out of range for SQLite storage")]
    SenderIdOutOfRange,
    /// A stored row could not be converted into valid domain data.
    #[error("SQLite store contains invalid data: {0}")]
    InvalidData(&'static str),
    /// A caller supplied a value that cannot be stored.
    #[error("invalid store input: {0}")]
    InvalidInput(&'static str),
    /// The session already has an active run.
    #[error("an active run already exists for session {session_id}")]
    ActiveRunExists {
        /// Session that already has an active run.
        session_id: String,
    },
    /// The run state machine does not allow this status change.
    #[error("invalid run transition from {from} to {to}")]
    InvalidRunTransition {
        /// Current run status.
        from: RunStatus,
        /// Requested next status.
        to: RunStatus,
    },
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

/// A run row as stored in SQLite.
///
/// Runs track identifiers, status, and timestamps only; prompt text is never
/// stored here. The manual [`fmt::Debug`] implementation renders the safe
/// metadata fields explicitly.
#[derive(Clone, PartialEq, Eq)]
pub struct RunRecord {
    /// Auto-incrementing run identifier.
    pub id: i64,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// OpenCode session the run belongs to.
    pub session_id: String,
    /// Optional client prompt message ID (`msg...`).
    pub prompt_message_id: Option<String>,
    /// Current run status.
    pub status: RunStatus,
    /// Unix timestamp (seconds) when the run was created.
    pub created_at: i64,
    /// Unix timestamp (seconds) when the run was last updated.
    pub updated_at: i64,
}

impl fmt::Debug for RunRecord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RunRecord")
            .field("id", &self.id)
            .field("chat_id", &self.chat_id)
            .field("session_id", &self.session_id)
            .field("prompt_message_id", &self.prompt_message_id)
            .field("status", &self.status)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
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
            if version < 2 {
                transaction
                    .execute_batch(SCHEMA_V2)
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

    /// Returns the active session ID for a chat, if one is set.
    ///
    /// Returns `Ok(None)` when the chat has no row or its `session_id` is
    /// `NULL`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    pub fn get_session(&self, chat_id: i64) -> Result<Option<String>, StoreError> {
        self.conn
            .query_row(
                "SELECT session_id FROM chat_state
                 WHERE chat_id = ?1 AND session_id IS NOT NULL",
                [chat_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(StoreError::Read)
    }

    /// Stores or replaces the active session ID for a chat.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an empty or whitespace-only
    /// session ID, or [`StoreError`] if the upsert fails.
    pub fn set_session(&self, chat_id: i64, session_id: &str) -> Result<(), StoreError> {
        validate_session_id(session_id)?;
        let updated_at = unix_now();
        self.conn
            .execute(
                "INSERT INTO chat_state (chat_id, session_id, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(chat_id) DO UPDATE SET
                     session_id = excluded.session_id,
                     updated_at = excluded.updated_at",
                params![chat_id, session_id, updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(())
    }

    /// Clears the active session ID for a chat without deleting the row.
    ///
    /// Returns `true` only when a non-null session ID was cleared; missing
    /// rows and already-cleared chats return `false`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the update fails.
    pub fn clear_session(&self, chat_id: i64) -> Result<bool, StoreError> {
        let updated_at = unix_now();
        let changed = self
            .conn
            .execute(
                "UPDATE chat_state
                 SET session_id = NULL, updated_at = ?2
                 WHERE chat_id = ?1 AND session_id IS NOT NULL",
                params![chat_id, updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Returns the active run (`running` or `awaiting_input`) for a session.
    ///
    /// At most one active run can exist per session; the partial unique index
    /// enforces this in SQLite.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an empty or whitespace-only
    /// session ID, or [`StoreError`] if the query fails or stored data is
    /// invalid.
    pub fn active_run(&self, session_id: &str) -> Result<Option<RunRecord>, StoreError> {
        validate_session_id(session_id)?;
        let raw = self
            .conn
            .query_row(
                "SELECT id, chat_id, session_id, prompt_message_id, status, created_at, updated_at
                 FROM runs
                 WHERE session_id = ?1 AND status IN ('running','awaiting_input')
                 ORDER BY id ASC
                 LIMIT 1",
                [session_id],
                RawRunRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        raw.map(RawRunRow::into_record).transpose()
    }

    /// Returns all active runs (`running` or `awaiting_input`) ordered by ID.
    ///
    /// Used by the daemon event loop to reconcile active runs after a
    /// reconnect or restart. Terminal runs are never returned.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn active_runs(&self) -> Result<Vec<RunRecord>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, chat_id, session_id, prompt_message_id, status, created_at, updated_at
                 FROM runs
                 WHERE status IN ('running','awaiting_input')
                 ORDER BY id ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement.query([]).map_err(StoreError::Read)?;
        let mut runs = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            runs.push(
                RawRunRow::from_row(row)
                    .map_err(StoreError::Read)?
                    .into_record()?,
            );
        }
        Ok(runs)
    }

    /// Returns one run by ID, if present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn get_run(&self, run_id: i64) -> Result<Option<RunRecord>, StoreError> {
        let raw = self
            .conn
            .query_row(
                "SELECT id, chat_id, session_id, prompt_message_id, status, created_at, updated_at
                 FROM runs
                 WHERE id = ?1",
                [run_id],
                RawRunRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        raw.map(RawRunRow::into_record).transpose()
    }

    /// Creates a new run in `running` status.
    ///
    /// Fails with [`StoreError::ActiveRunExists`] when the session already
    /// has an active run, enforcing one active run per session. The partial
    /// unique index is the final guard if two writers race.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an empty session ID or an
    /// empty prompt message ID, [`StoreError::ActiveRunExists`] when the
    /// session already has an active run, or [`StoreError`] if the insert
    /// fails.
    pub fn create_run(
        &self,
        chat_id: i64,
        session_id: &str,
        prompt_message_id: Option<&str>,
        now: i64,
    ) -> Result<RunRecord, StoreError> {
        validate_session_id(session_id)?;
        if prompt_message_id.is_some_and(|id| id.trim().is_empty()) {
            return Err(StoreError::InvalidInput(
                "prompt message ID must not be empty",
            ));
        }

        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let existing: Option<i64> = transaction
            .query_row(
                "SELECT id FROM runs
                 WHERE session_id = ?1 AND status IN ('running','awaiting_input')
                 LIMIT 1",
                [session_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::Read)?;
        if existing.is_some() {
            return Err(StoreError::ActiveRunExists {
                session_id: session_id.to_owned(),
            });
        }

        let inserted = transaction.execute(
            "INSERT INTO runs (
                 chat_id,
                 session_id,
                 prompt_message_id,
                 status,
                 created_at,
                 updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![
                chat_id,
                session_id,
                prompt_message_id,
                RunStatus::Running.as_str(),
                now,
            ],
        );
        match inserted {
            Ok(_) => {}
            Err(error) if is_unique_violation(&error) => {
                return Err(StoreError::ActiveRunExists {
                    session_id: session_id.to_owned(),
                });
            }
            Err(error) => return Err(StoreError::Write(error)),
        }

        let id = transaction.last_insert_rowid();
        transaction.commit().map_err(StoreError::Write)?;
        Ok(RunRecord {
            id,
            chat_id,
            session_id: session_id.to_owned(),
            prompt_message_id: prompt_message_id.map(str::to_owned),
            status: RunStatus::Running,
            created_at: now,
            updated_at: now,
        })
    }

    /// Transitions a run to `next` at timestamp `now`.
    ///
    /// Returns `Ok(false)` when no run with `run_id` exists. Invalid
    /// transitions, including any outgoing transition from a terminal run,
    /// return [`StoreError::InvalidRunTransition`] and leave the row unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidRunTransition`] when the core state
    /// machine rejects the change, or [`StoreError`] if the read or update
    /// fails or stored data is invalid.
    pub fn transition_run(
        &self,
        run_id: i64,
        next: RunStatus,
        now: i64,
    ) -> Result<bool, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let current: Option<String> = transaction
            .query_row("SELECT status FROM runs WHERE id = ?1", [run_id], |row| {
                row.get(0)
            })
            .optional()
            .map_err(StoreError::Read)?;
        let Some(current) = current else {
            return Ok(false);
        };
        let current = current
            .parse::<RunStatus>()
            .map_err(|_| StoreError::InvalidData("unknown run status"))?;
        if !current.can_transition_to(next) {
            return Err(StoreError::InvalidRunTransition {
                from: current,
                to: next,
            });
        }
        let changed = transaction
            .execute(
                "UPDATE runs
                 SET status = ?2, updated_at = ?3
                 WHERE id = ?1",
                params![run_id, next.as_str(), now],
            )
            .map_err(StoreError::Write)?;
        transaction.commit().map_err(StoreError::Write)?;
        Ok(changed == 1)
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

struct RawRunRow {
    id: i64,
    chat_id: i64,
    session_id: String,
    prompt_message_id: Option<String>,
    status: String,
    created_at: i64,
    updated_at: i64,
}

impl RawRunRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            chat_id: row.get(1)?,
            session_id: row.get(2)?,
            prompt_message_id: row.get(3)?,
            status: row.get(4)?,
            created_at: row.get(5)?,
            updated_at: row.get(6)?,
        })
    }

    fn into_record(self) -> Result<RunRecord, StoreError> {
        let status = self
            .status
            .parse::<RunStatus>()
            .map_err(|_| StoreError::InvalidData("unknown run status"))?;
        Ok(RunRecord {
            id: self.id,
            chat_id: self.chat_id,
            session_id: self.session_id,
            prompt_message_id: self.prompt_message_id,
            status,
            created_at: self.created_at,
            updated_at: self.updated_at,
        })
    }
}

fn validate_session_id(session_id: &str) -> Result<(), StoreError> {
    if session_id.trim().is_empty() {
        Err(StoreError::InvalidInput("session ID must not be empty"))
    } else {
        Ok(())
    }
}

fn is_unique_violation(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(ffi_error, _)
            if ffi_error.code == rusqlite::ffi::ErrorCode::ConstraintViolation
                && ffi_error.extended_code.get() == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
    )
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
