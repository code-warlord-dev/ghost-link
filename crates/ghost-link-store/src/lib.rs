//! SQLite persistence and migrations for GhostLink.
//!
//! Phase 2.1b added the durable `inbox` table (schema v1), Phase 2.3a added
//! `chat_state` and `runs` (schema v2), Phase 2.3c added `pending_actions`
//! and `queued_prompts` (schema v3), and Phase 3.1 extends `pending_actions`
//! with Telegram message IDs and permission request context (schema v4), all
//! with stepwise in-place migrations that preserve existing rows. Later phases
//! add the outbox. The store is synchronous and opens database files with
//! restrictive `0600` permissions on Unix; the daemon creates the parent state
//! directory with mode `0700`.

use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghost_link_core::{AcceptedUpdate, RunStatus};
use rusqlite::{Connection, OptionalExtension, params};
use thiserror::Error;

/// Current SQLite schema version stored in `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 4;

/// Kind value for pending actions that offer Queue / Interrupt-and-send choice.
pub const PENDING_ACTION_KIND_BUSY_CHOICE: &str = "busy_choice";
/// Kind value for the initial permission request (Once / Always / Deny).
pub const PENDING_ACTION_KIND_PERMISSION_CHOICE: &str = "permission_choice";
/// Kind value for the Always-rule confirmation (Confirm always / Deny).
pub const PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM: &str = "permission_always_confirm";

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

const SCHEMA_V3: &str = r"
CREATE TABLE pending_actions (
    key TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    from_id INTEGER NOT NULL,
    session_id TEXT NULL,
    prompt_text TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    consumed_at INTEGER NULL
);

CREATE INDEX pending_actions_expires_at
    ON pending_actions(expires_at);

CREATE TABLE queued_prompts (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    prompt_text TEXT NOT NULL,
    prompt_message_id TEXT NOT NULL,
    priority INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);

CREATE INDEX queued_prompts_next
    ON queued_prompts(session_id, priority DESC, id ASC);
";

const SCHEMA_V4: &str = r"
ALTER TABLE pending_actions ADD COLUMN message_id INTEGER NULL;
ALTER TABLE pending_actions ADD COLUMN permission_request_id TEXT NULL;
ALTER TABLE pending_actions ADD COLUMN permission_action TEXT NULL;
ALTER TABLE pending_actions ADD COLUMN permission_resources TEXT NULL;
ALTER TABLE pending_actions ADD COLUMN permission_save TEXT NULL;

CREATE INDEX pending_actions_permission_request
    ON pending_actions(permission_request_id);

CREATE UNIQUE INDEX pending_actions_one_active_permission
    ON pending_actions(permission_request_id)
    WHERE permission_request_id IS NOT NULL AND consumed_at IS NULL;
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
    /// A pending action with the same short key already exists.
    #[error("a pending action with this key already exists")]
    PendingActionExists,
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

/// Permission request context attached to permission pending actions.
///
/// `resources` contains the full command/resource strings and `save` the exact
/// rule patterns that an `always` decision would save. Both are untrusted
/// OpenCode content and are redacted in [`fmt::Debug`].
#[derive(Clone, PartialEq, Eq)]
pub struct PendingPermission {
    /// OpenCode permission request ID used for the reply endpoint.
    pub request_id: String,
    /// Permission action, for example `shell`, `edit`, or `external_directory`.
    pub action: String,
    /// Full resources requiring approval; for shell the full command is `resources[0]`.
    pub resources: Vec<String>,
    /// Resource patterns that `always` would save; for shell the rule is `save[0]`.
    pub save: Vec<String>,
}

impl fmt::Debug for PendingPermission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingPermission")
            .field("request_id", &self.request_id)
            .field("action", &self.action)
            .field("resources", &"[REDACTED]")
            .field("save", &"[REDACTED]")
            .finish()
    }
}

/// A new pending action to persist.
///
/// The manual [`fmt::Debug`] implementation redacts the short callback key (a
/// bearer selector until consumed/expired), the stored prompt text, and any
/// permission resources/save patterns.
#[derive(Clone, PartialEq, Eq)]
pub struct NewPendingAction {
    /// Short random key embedded in Telegram callback data.
    pub key: String,
    /// Action kind, for example [`PENDING_ACTION_KIND_BUSY_CHOICE`].
    pub kind: String,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Numeric Telegram sender identifier the action is bound to.
    pub from_id: u64,
    /// OpenCode session the action belongs to, when applicable.
    pub session_id: Option<String>,
    /// Prompt text held locally until the user chooses an action.
    ///
    /// Permission pending actions leave this empty; permission data lives in
    /// [`Self::permission`].
    pub prompt_text: String,
    /// Telegram message ID carrying the action's inline keyboard, when sent.
    pub message_id: Option<i64>,
    /// Permission request context for permission pending actions.
    pub permission: Option<PendingPermission>,
    /// Unix timestamp (seconds) when the action was created.
    pub created_at: i64,
    /// Unix timestamp (seconds) after which the action is expired.
    pub expires_at: i64,
}

impl fmt::Debug for NewPendingAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewPendingAction")
            .field("key", &"[REDACTED]")
            .field("kind", &self.kind)
            .field("chat_id", &self.chat_id)
            .field("from_id", &self.from_id)
            .field("session_id", &self.session_id)
            .field("prompt_text", &"[REDACTED]")
            .field("message_id", &self.message_id)
            .field("permission", &self.permission)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// A pending action row as stored in SQLite.
///
/// The manual [`fmt::Debug`] implementation redacts `key`, `prompt_text`, and
/// permission resources/save patterns.
#[derive(Clone, PartialEq, Eq)]
pub struct PendingAction {
    /// Short random key embedded in Telegram callback data.
    pub key: String,
    /// Action kind, for example [`PENDING_ACTION_KIND_BUSY_CHOICE`].
    pub kind: String,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Numeric Telegram sender identifier the action is bound to.
    pub from_id: u64,
    /// OpenCode session the action belongs to, when applicable.
    pub session_id: Option<String>,
    /// Prompt text held locally until the user chooses an action.
    pub prompt_text: String,
    /// Telegram message ID carrying the action's inline keyboard, when sent.
    pub message_id: Option<i64>,
    /// Permission request context for permission pending actions.
    pub permission: Option<PendingPermission>,
    /// Unix timestamp (seconds) when the action was created.
    pub created_at: i64,
    /// Unix timestamp (seconds) after which the action is expired.
    pub expires_at: i64,
    /// Unix timestamp (seconds) when the action was consumed, if ever.
    pub consumed_at: Option<i64>,
}

impl fmt::Debug for PendingAction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingAction")
            .field("key", &"[REDACTED]")
            .field("kind", &self.kind)
            .field("chat_id", &self.chat_id)
            .field("from_id", &self.from_id)
            .field("session_id", &self.session_id)
            .field("prompt_text", &"[REDACTED]")
            .field("message_id", &self.message_id)
            .field("permission", &self.permission)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field("consumed_at", &self.consumed_at)
            .finish()
    }
}

/// Result of atomically claiming an expired permission action together with
/// its unconsumed permission siblings in the same session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimedExpiredPermission {
    /// The expired action claimed by key (already marked consumed).
    pub action: PendingAction,
    /// Other unconsumed permission actions in the same session that were
    /// consumed in the same transaction (for stale-keyboard cleanup).
    pub siblings: Vec<PendingAction>,
}

/// Outcome of atomically consuming a pending action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakePendingAction {
    /// The action matched user/chat, was unexpired and unconsumed, and is now
    /// consumed exactly once.
    Taken(Box<PendingAction>),
    /// The key is unknown, already consumed, or belongs to another user/chat.
    /// Callers must not distinguish these cases to the user.
    NotFoundOrUnauthorized,
    /// The key exists for this user/chat but its TTL has elapsed. The row is
    /// not returned as taken and cannot be consumed later.
    Expired,
}

/// A new locally queued prompt to persist.
///
/// The manual [`fmt::Debug`] implementation redacts the prompt text.
#[derive(Clone, PartialEq, Eq)]
pub struct NewQueuedPrompt {
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// OpenCode session the prompt is queued for.
    pub session_id: String,
    /// Prompt text stored locally until the queued prompt is dispatched.
    pub prompt_text: String,
    /// Client prompt message ID (`msg_<uuid>`) reserved at enqueue time.
    pub prompt_message_id: String,
    /// Queue priority; higher values are dispatched first.
    pub priority: i64,
    /// Unix timestamp (seconds) when the prompt was queued.
    pub created_at: i64,
}

impl fmt::Debug for NewQueuedPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewQueuedPrompt")
            .field("chat_id", &self.chat_id)
            .field("session_id", &self.session_id)
            .field("prompt_text", &"[REDACTED]")
            .field("prompt_message_id", &self.prompt_message_id)
            .field("priority", &self.priority)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// A locally queued prompt row as stored in SQLite.
///
/// The manual [`fmt::Debug`] implementation redacts `prompt_text`.
#[derive(Clone, PartialEq, Eq)]
pub struct QueuedPrompt {
    /// Auto-incrementing queue row identifier.
    pub id: i64,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// OpenCode session the prompt is queued for.
    pub session_id: String,
    /// Prompt text stored locally until dispatched.
    pub prompt_text: String,
    /// Client prompt message ID (`msg_<uuid>`) reserved at enqueue time.
    pub prompt_message_id: String,
    /// Queue priority; higher values are dispatched first.
    pub priority: i64,
    /// Unix timestamp (seconds) when the prompt was queued.
    pub created_at: i64,
}

impl fmt::Debug for QueuedPrompt {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("QueuedPrompt")
            .field("id", &self.id)
            .field("chat_id", &self.chat_id)
            .field("session_id", &self.session_id)
            .field("prompt_text", &"[REDACTED]")
            .field("prompt_message_id", &self.prompt_message_id)
            .field("priority", &self.priority)
            .field("created_at", &self.created_at)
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
            if version < 3 {
                transaction
                    .execute_batch(SCHEMA_V3)
                    .map_err(StoreError::Initialize)?;
            }
            if version < 4 {
                transaction
                    .execute_batch(SCHEMA_V4)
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

    /// Inserts a new pending action.
    ///
    /// Keys are unique. Permission pending actions require
    /// [`NewPendingAction::permission`] and leave `prompt_text` empty;
    /// non-permission actions require non-empty prompt text and no permission
    /// context. At most one unconsumed permission action may exist per OpenCode
    /// request ID. Prompt text, keys, and permission resources are never
    /// included in errors or `Debug` output.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for invalid fields,
    /// [`StoreError::SenderIdOutOfRange`] when `from_id` does not fit SQLite's
    /// signed integer range, [`StoreError::PendingActionExists`] when the key
    /// or active permission request is already used, or [`StoreError`] if the
    /// insert fails.
    pub fn create_pending_action(
        &self,
        action: &NewPendingAction,
    ) -> Result<PendingAction, StoreError> {
        validate_non_blank("pending action key must not be empty", &action.key)?;
        validate_non_blank("pending action kind must not be empty", &action.kind)?;
        if let Some(session_id) = action.session_id.as_deref() {
            validate_session_id(session_id)?;
        }
        if let Some(message_id) = action.message_id
            && message_id <= 0
        {
            return Err(StoreError::InvalidInput(
                "pending action message ID must be positive",
            ));
        }
        if is_permission_action_kind(&action.kind) {
            let Some(permission) = action.permission.as_ref() else {
                return Err(StoreError::InvalidInput(
                    "permission pending action requires permission context",
                ));
            };
            validate_non_blank(
                "permission request ID must not be empty",
                &permission.request_id,
            )?;
            validate_non_blank("permission action must not be empty", &permission.action)?;
        } else {
            if action.permission.is_some() {
                return Err(StoreError::InvalidInput(
                    "only permission pending actions may carry permission context",
                ));
            }
            validate_non_blank(
                "pending action prompt text must not be empty",
                &action.prompt_text,
            )?;
        }

        let permission_request_id = action
            .permission
            .as_ref()
            .map(|permission| permission.request_id.as_str());
        let permission_action = action
            .permission
            .as_ref()
            .map(|permission| permission.action.as_str());
        let permission_resources = match action.permission.as_ref() {
            Some(permission) => {
                Some(serde_json::to_string(&permission.resources).map_err(|_| {
                    StoreError::InvalidInput("invalid pending permission resources")
                })?)
            }
            None => None,
        };
        let permission_save = match action.permission.as_ref() {
            Some(permission) => {
                Some(serde_json::to_string(&permission.save).map_err(|_| {
                    StoreError::InvalidInput("invalid pending permission save rules")
                })?)
            }
            None => None,
        };
        let from_id = i64::try_from(action.from_id).map_err(|_| StoreError::SenderIdOutOfRange)?;
        let inserted = self.conn.execute(
            "INSERT INTO pending_actions (
                 key,
                 kind,
                 chat_id,
                 from_id,
                 session_id,
                 prompt_text,
                 created_at,
                 expires_at,
                 consumed_at,
                 message_id,
                 permission_request_id,
                 permission_action,
                 permission_resources,
                 permission_save
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, ?11, ?12, ?13)",
            params![
                action.key,
                action.kind,
                action.chat_id,
                from_id,
                action.session_id.as_deref(),
                action.prompt_text,
                action.created_at,
                action.expires_at,
                action.message_id,
                permission_request_id,
                permission_action,
                permission_resources,
                permission_save,
            ],
        );
        match inserted {
            Ok(_) => Ok(PendingAction {
                key: action.key.clone(),
                kind: action.kind.clone(),
                chat_id: action.chat_id,
                from_id: action.from_id,
                session_id: action.session_id.clone(),
                prompt_text: action.prompt_text.clone(),
                message_id: action.message_id,
                permission: action.permission.clone(),
                created_at: action.created_at,
                expires_at: action.expires_at,
                consumed_at: None,
            }),
            Err(error) if is_unique_violation(&error) => Err(StoreError::PendingActionExists),
            Err(error) => Err(StoreError::Write(error)),
        }
    }

    /// Returns one pending action by key, if present.
    ///
    /// Intended for tests and diagnostics; user-facing callers must use
    /// [`Self::take_pending_action`] or [`Self::take_pending_action_for_kind`]
    /// so one-time and TTL rules are enforced.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn get_pending_action(&self, key: &str) -> Result<Option<PendingAction>, StoreError> {
        load_pending_action(&self.conn, key)
    }

    /// Atomically consumes a pending action if it is valid for this user/chat.
    ///
    /// An action can be taken at most once: a matching unconsumed, unexpired
    /// row gets `consumed_at = now` inside a transaction. Wrong user/chat and
    /// already-consumed rows are left untouched and reported as
    /// [`TakePendingAction::NotFoundOrUnauthorized`] so callers do not reveal
    /// whether a key exists. Expired rows are never consumed and report
    /// [`TakePendingAction::Expired`]. TTL is valid while `expires_at > now`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the transaction, read, or update fails or
    /// stored data is invalid.
    pub fn take_pending_action(
        &self,
        key: &str,
        from_id: u64,
        chat_id: i64,
        now: i64,
    ) -> Result<TakePendingAction, StoreError> {
        self.take_pending_action_internal(key, from_id, chat_id, now, None)
    }

    /// Atomically consumes a pending action only when it has `expected_kind`.
    ///
    /// Behaves like [`Self::take_pending_action`], but a key whose stored kind
    /// differs from `expected_kind` is treated as unauthorized/unavailable
    /// without consuming the row. This prevents a callback with the wrong
    /// action prefix from consuming another action kind.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank kind, or
    /// [`StoreError`] if the transaction, read, or update fails or stored data
    /// is invalid.
    pub fn take_pending_action_for_kind(
        &self,
        key: &str,
        from_id: u64,
        chat_id: i64,
        now: i64,
        expected_kind: &str,
    ) -> Result<TakePendingAction, StoreError> {
        validate_non_blank("pending action kind must not be empty", expected_kind)?;
        self.take_pending_action_internal(key, from_id, chat_id, now, Some(expected_kind))
    }

    fn take_pending_action_internal(
        &self,
        key: &str,
        from_id: u64,
        chat_id: i64,
        now: i64,
        expected_kind: Option<&str>,
    ) -> Result<TakePendingAction, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut action) = load_pending_action(&transaction, key)? else {
            return Ok(TakePendingAction::NotFoundOrUnauthorized);
        };
        if action.from_id != from_id || action.chat_id != chat_id {
            return Ok(TakePendingAction::NotFoundOrUnauthorized);
        }
        let stored_from_id = i64::try_from(action.from_id)
            .map_err(|_| StoreError::InvalidData("pending action sender ID out of range"))?;
        if let Some(expected_kind) = expected_kind
            && action.kind != expected_kind
        {
            return Ok(TakePendingAction::NotFoundOrUnauthorized);
        }
        if action.consumed_at.is_some() {
            return Ok(TakePendingAction::NotFoundOrUnauthorized);
        }
        if action.expires_at <= now {
            return Ok(TakePendingAction::Expired);
        }

        let changed = match expected_kind {
            Some(expected_kind) => transaction
                .execute(
                    "UPDATE pending_actions
                     SET consumed_at = ?2
                     WHERE key = ?1
                       AND kind = ?5
                       AND from_id = ?3
                       AND chat_id = ?4
                       AND consumed_at IS NULL
                       AND expires_at > ?2",
                    params![key, now, stored_from_id, chat_id, expected_kind],
                )
                .map_err(StoreError::Write)?,
            None => transaction
                .execute(
                    "UPDATE pending_actions
                     SET consumed_at = ?2
                     WHERE key = ?1
                       AND from_id = ?3
                       AND chat_id = ?4
                       AND consumed_at IS NULL
                       AND expires_at > ?2",
                    params![key, now, stored_from_id, chat_id],
                )
                .map_err(StoreError::Write)?,
        };
        if changed != 1 {
            return Ok(TakePendingAction::NotFoundOrUnauthorized);
        }
        transaction.commit().map_err(StoreError::Write)?;
        action.consumed_at = Some(now);
        Ok(TakePendingAction::Taken(Box::new(action)))
    }

    /// Atomically claims an expired permission pending action by key.
    ///
    /// Only unconsumed permission actions (`permission_choice` or
    /// `permission_always_confirm`) whose TTL has elapsed (`expires_at <= now`)
    /// are claimed; busy-choice actions are never touched. Concurrent callers
    /// and user callbacks race on `consumed_at`: only one caller can claim or
    /// take an action, so expiry auto-deny and button clicks cannot both send
    /// a decision.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the transaction, read, or update fails or
    /// stored data is invalid.
    pub fn take_expired_permission_action(
        &self,
        key: &str,
        now: i64,
    ) -> Result<Option<PendingAction>, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut action) = load_pending_action(&transaction, key)? else {
            return Ok(None);
        };
        if action.consumed_at.is_some()
            || !is_permission_action_kind(&action.kind)
            || action.expires_at > now
        {
            return Ok(None);
        }
        let changed = transaction
            .execute(
                "UPDATE pending_actions
                 SET consumed_at = ?2
                 WHERE key = ?1
                   AND consumed_at IS NULL
                   AND expires_at <= ?2
                   AND kind IN ('permission_choice', 'permission_always_confirm')",
                params![key, now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        transaction.commit().map_err(StoreError::Write)?;
        action.consumed_at = Some(now);
        Ok(Some(action))
    }

    /// Atomically claims an expired permission action and consumes all of its
    /// unconsumed permission siblings in the same session.
    ///
    /// This is the expiry-auto-deny claim: because the expired action and its
    /// session siblings are consumed in one transaction, concurrent expiry
    /// tasks for sibling requests cannot both send a session-wide `reject`.
    /// Busy-choice actions are never touched. Returns `None` when the key is
    /// missing, consumed, not a permission action, or not yet expired.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the transaction, read, or update fails or
    /// stored data is invalid.
    pub fn claim_expired_permission_action(
        &self,
        key: &str,
        now: i64,
    ) -> Result<Option<ClaimedExpiredPermission>, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut action) = load_pending_action(&transaction, key)? else {
            return Ok(None);
        };
        if action.consumed_at.is_some()
            || !is_permission_action_kind(&action.kind)
            || action.expires_at > now
        {
            return Ok(None);
        }
        let changed = transaction
            .execute(
                "UPDATE pending_actions
                 SET consumed_at = ?2
                 WHERE key = ?1
                   AND consumed_at IS NULL
                   AND expires_at <= ?2
                   AND kind IN ('permission_choice', 'permission_always_confirm')",
                params![key, now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        action.consumed_at = Some(now);
        let mut siblings = match action.session_id.as_deref() {
            Some(session_id) => {
                let mut statement = transaction
                    .prepare(
                        "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
                                created_at, expires_at, consumed_at, message_id,
                                permission_request_id, permission_action,
                                permission_resources, permission_save
                         FROM pending_actions
                         WHERE session_id = ?1
                           AND key <> ?2
                           AND consumed_at IS NULL
                           AND kind IN ('permission_choice', 'permission_always_confirm')
                         ORDER BY created_at ASC, key ASC",
                    )
                    .map_err(StoreError::Read)?;
                let mut rows = statement
                    .query(params![session_id, key])
                    .map_err(StoreError::Read)?;
                let mut siblings = Vec::new();
                while let Some(row) = rows.next().map_err(StoreError::Read)? {
                    siblings.push(
                        RawPendingActionRow::from_row(row)
                            .map_err(StoreError::Read)?
                            .into_action()?,
                    );
                }
                siblings
            }
            None => Vec::new(),
        };
        for sibling in &mut siblings {
            transaction
                .execute(
                    "UPDATE pending_actions
                     SET consumed_at = ?2
                     WHERE key = ?1 AND consumed_at IS NULL",
                    params![sibling.key, now],
                )
                .map_err(StoreError::Write)?;
            sibling.consumed_at = Some(now);
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(ClaimedExpiredPermission { action, siblings }))
    }

    /// Atomically consumes all unconsumed permission actions for a session.
    ///
    /// Used when a session-wide `reject` clears sibling permission requests:
    /// OpenCode `reject` cancels every other pending permission request in the
    /// session. Busy-choice actions and queued prompts are never affected.
    /// Returns the consumed actions so callers can abort expiry tasks and
    /// remove stale keyboards.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, or
    /// [`StoreError`] if the transaction, read, or update fails or stored data
    /// is invalid.
    pub fn invalidate_pending_permissions_for_session(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<Vec<PendingAction>, StoreError> {
        validate_session_id(session_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let mut actions = {
            let mut statement = transaction
                .prepare(
                    "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
                            created_at, expires_at, consumed_at, message_id,
                            permission_request_id, permission_action, permission_resources,
                            permission_save
                     FROM pending_actions
                     WHERE session_id = ?1
                       AND consumed_at IS NULL
                       AND kind IN ('permission_choice', 'permission_always_confirm')
                     ORDER BY created_at ASC, key ASC",
                )
                .map_err(StoreError::Read)?;
            let mut rows = statement.query([session_id]).map_err(StoreError::Read)?;
            let mut actions = Vec::new();
            while let Some(row) = rows.next().map_err(StoreError::Read)? {
                actions.push(
                    RawPendingActionRow::from_row(row)
                        .map_err(StoreError::Read)?
                        .into_action()?,
                );
            }
            actions
        };
        if actions.is_empty() {
            transaction.commit().map_err(StoreError::Write)?;
            return Ok(actions);
        }
        for action in &mut actions {
            transaction
                .execute(
                    "UPDATE pending_actions
                     SET consumed_at = ?2
                     WHERE key = ?1 AND consumed_at IS NULL",
                    params![action.key, now],
                )
                .map_err(StoreError::Write)?;
            action.consumed_at = Some(now);
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(actions)
    }

    /// Atomically consumes unconsumed permission actions for one OpenCode
    /// request ID (for example after a `permission.replied` event).
    ///
    /// Busy-choice actions and queued prompts are never affected.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank request ID, or
    /// [`StoreError`] if the transaction, read, or update fails or stored data
    /// is invalid.
    pub fn invalidate_pending_permissions_for_request(
        &self,
        request_id: &str,
        now: i64,
    ) -> Result<Vec<PendingAction>, StoreError> {
        validate_non_blank("permission request ID must not be empty", request_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let mut actions = {
            let mut statement = transaction
                .prepare(
                    "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
                            created_at, expires_at, consumed_at, message_id,
                            permission_request_id, permission_action, permission_resources,
                            permission_save
                     FROM pending_actions
                     WHERE permission_request_id = ?1
                       AND consumed_at IS NULL
                       AND kind IN ('permission_choice', 'permission_always_confirm')
                     ORDER BY created_at ASC, key ASC",
                )
                .map_err(StoreError::Read)?;
            let mut rows = statement.query([request_id]).map_err(StoreError::Read)?;
            let mut actions = Vec::new();
            while let Some(row) = rows.next().map_err(StoreError::Read)? {
                actions.push(
                    RawPendingActionRow::from_row(row)
                        .map_err(StoreError::Read)?
                        .into_action()?,
                );
            }
            actions
        };
        if actions.is_empty() {
            transaction.commit().map_err(StoreError::Write)?;
            return Ok(actions);
        }
        for action in &mut actions {
            transaction
                .execute(
                    "UPDATE pending_actions
                     SET consumed_at = ?2
                     WHERE key = ?1 AND consumed_at IS NULL",
                    params![action.key, now],
                )
                .map_err(StoreError::Write)?;
            action.consumed_at = Some(now);
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(actions)
    }

    /// Returns whether any pending action was ever created for a permission
    /// request ID.
    ///
    /// Consumed rows are retained, so this also detects redelivered
    /// `permission.asked` events for requests that were already answered or
    /// expired.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank request ID, or
    /// [`StoreError`] if the query fails.
    pub fn permission_request_seen(&self, request_id: &str) -> Result<bool, StoreError> {
        validate_non_blank("permission request ID must not be empty", request_id)?;
        let found: Option<i64> = self
            .conn
            .query_row(
                "SELECT 1 FROM pending_actions
                 WHERE permission_request_id = ?1
                 LIMIT 1",
                [request_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::Read)?;
        Ok(found.is_some())
    }

    /// Stores the Telegram message ID carrying a pending action's keyboard.
    ///
    /// Returns `true` when the row exists and was updated.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a non-positive message ID, or
    /// [`StoreError`] if the update fails.
    pub fn set_pending_action_message_id(
        &self,
        key: &str,
        message_id: i64,
    ) -> Result<bool, StoreError> {
        if message_id <= 0 {
            return Err(StoreError::InvalidInput(
                "pending action message ID must be positive",
            ));
        }
        let changed = self
            .conn
            .execute(
                "UPDATE pending_actions SET message_id = ?2 WHERE key = ?1",
                params![key, message_id],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Lists all unconsumed permission pending actions ordered by creation.
    ///
    /// Used during reconciliation to resume expiry timers after a restart and
    /// auto-deny already expired actions. Busy-choice actions are excluded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn list_unconsumed_permission_actions(&self) -> Result<Vec<PendingAction>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
                        created_at, expires_at, consumed_at, message_id,
                        permission_request_id, permission_action, permission_resources,
                        permission_save
                 FROM pending_actions
                 WHERE consumed_at IS NULL
                   AND kind IN ('permission_choice', 'permission_always_confirm')
                 ORDER BY created_at ASC, key ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement.query([]).map_err(StoreError::Read)?;
        let mut actions = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            actions.push(
                RawPendingActionRow::from_row(row)
                    .map_err(StoreError::Read)?
                    .into_action()?,
            );
        }
        Ok(actions)
    }

    /// Inserts a prompt into the local per-session queue.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, prompt
    /// text, or prompt message ID, or [`StoreError`] if the insert fails.
    pub fn enqueue_prompt(&self, prompt: &NewQueuedPrompt) -> Result<QueuedPrompt, StoreError> {
        validate_session_id(&prompt.session_id)?;
        validate_non_blank("prompt text must not be empty", &prompt.prompt_text)?;
        validate_non_blank(
            "prompt message ID must not be empty",
            &prompt.prompt_message_id,
        )?;
        let inserted = self
            .conn
            .execute(
                "INSERT INTO queued_prompts (
                     chat_id,
                     session_id,
                     prompt_text,
                     prompt_message_id,
                     priority,
                     created_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    prompt.chat_id,
                    prompt.session_id,
                    prompt.prompt_text,
                    prompt.prompt_message_id,
                    prompt.priority,
                    prompt.created_at,
                ],
            )
            .map_err(StoreError::Write)?;
        if inserted != 1 {
            return Err(StoreError::Write(rusqlite::Error::QueryReturnedNoRows));
        }
        Ok(QueuedPrompt {
            id: self.conn.last_insert_rowid(),
            chat_id: prompt.chat_id,
            session_id: prompt.session_id.clone(),
            prompt_text: prompt.prompt_text.clone(),
            prompt_message_id: prompt.prompt_message_id.clone(),
            priority: prompt.priority,
            created_at: prompt.created_at,
        })
    }

    /// Atomically claims and removes the next queued prompt for a session.
    ///
    /// Higher `priority` values are dispatched first; equal priorities are
    /// FIFO by ascending row ID. The selected row is deleted inside the same
    /// transaction, so concurrent callers can never receive the same prompt.
    /// If prompt delivery fails after dequeue, callers must not re-enqueue or
    /// retry it automatically.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, or
    /// [`StoreError`] if the transaction, read, delete, or validation fails.
    pub fn dequeue_next_prompt(
        &self,
        session_id: &str,
    ) -> Result<Option<QueuedPrompt>, StoreError> {
        validate_session_id(session_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let raw = transaction
            .query_row(
                "SELECT id, chat_id, session_id, prompt_text, prompt_message_id, priority, created_at
                 FROM queued_prompts
                 WHERE session_id = ?1
                 ORDER BY priority DESC, id ASC
                 LIMIT 1",
                [session_id],
                RawQueuedPromptRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let prompt = raw.into_prompt()?;
        let deleted = transaction
            .execute("DELETE FROM queued_prompts WHERE id = ?1", [prompt.id])
            .map_err(StoreError::Write)?;
        if deleted != 1 {
            return Ok(None);
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(prompt))
    }

    /// Deletes all queued prompts for a session and returns how many were removed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, or
    /// [`StoreError`] if the delete fails.
    pub fn clear_queued_prompts(&self, session_id: &str) -> Result<usize, StoreError> {
        validate_session_id(session_id)?;
        let deleted = self
            .conn
            .execute(
                "DELETE FROM queued_prompts WHERE session_id = ?1",
                [session_id],
            )
            .map_err(StoreError::Write)?;
        Ok(deleted)
    }

    /// Counts queued prompts for a session.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, or
    /// [`StoreError`] if the query fails.
    pub fn queued_prompt_count(&self, session_id: &str) -> Result<usize, StoreError> {
        validate_session_id(session_id)?;
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM queued_prompts WHERE session_id = ?1",
                [session_id],
                |row| row.get(0),
            )
            .map_err(StoreError::Read)?;
        usize::try_from(count).map_err(|_| StoreError::InvalidData("negative queue count"))
    }

    /// Lists queued prompts for a session in dispatch order.
    ///
    /// Intended for tests and diagnostics; dispatch uses
    /// [`Self::dequeue_next_prompt`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, or
    /// [`StoreError`] if the query or row conversion fails.
    pub fn list_queued_prompts(&self, session_id: &str) -> Result<Vec<QueuedPrompt>, StoreError> {
        validate_session_id(session_id)?;
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, chat_id, session_id, prompt_text, prompt_message_id, priority, created_at
                 FROM queued_prompts
                 WHERE session_id = ?1
                 ORDER BY priority DESC, id ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement.query([session_id]).map_err(StoreError::Read)?;
        let mut prompts = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            prompts.push(
                RawQueuedPromptRow::from_row(row)
                    .map_err(StoreError::Read)?
                    .into_prompt()?,
            );
        }
        Ok(prompts)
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

/// Returns true when `kind` is a permission pending-action kind.
pub fn is_permission_action_kind(kind: &str) -> bool {
    matches!(
        kind,
        PENDING_ACTION_KIND_PERMISSION_CHOICE | PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM
    )
}

const SELECT_PENDING_ACTION_BY_KEY: &str =
    "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
        created_at, expires_at, consumed_at, message_id,
        permission_request_id, permission_action, permission_resources, permission_save
 FROM pending_actions
 WHERE key = ?1";

fn load_pending_action(
    conn: &rusqlite::Connection,
    key: &str,
) -> Result<Option<PendingAction>, StoreError> {
    let raw = conn
        .query_row(
            SELECT_PENDING_ACTION_BY_KEY,
            [key],
            RawPendingActionRow::from_row,
        )
        .optional()
        .map_err(StoreError::Read)?;
    raw.map(RawPendingActionRow::into_action).transpose()
}

struct RawPendingActionRow {
    key: String,
    kind: String,
    chat_id: i64,
    from_id: i64,
    session_id: Option<String>,
    prompt_text: String,
    created_at: i64,
    expires_at: i64,
    consumed_at: Option<i64>,
    message_id: Option<i64>,
    permission_request_id: Option<String>,
    permission_action: Option<String>,
    permission_resources: Option<String>,
    permission_save: Option<String>,
}

impl RawPendingActionRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            key: row.get(0)?,
            kind: row.get(1)?,
            chat_id: row.get(2)?,
            from_id: row.get(3)?,
            session_id: row.get(4)?,
            prompt_text: row.get(5)?,
            created_at: row.get(6)?,
            expires_at: row.get(7)?,
            consumed_at: row.get(8)?,
            message_id: row.get(9)?,
            permission_request_id: row.get(10)?,
            permission_action: row.get(11)?,
            permission_resources: row.get(12)?,
            permission_save: row.get(13)?,
        })
    }

    fn into_action(self) -> Result<PendingAction, StoreError> {
        let from_id = u64::try_from(self.from_id)
            .map_err(|_| StoreError::InvalidData("negative pending action sender ID"))?;
        let permission = match (
            self.permission_request_id,
            self.permission_action,
            self.permission_resources,
            self.permission_save,
        ) {
            (None, None, None, None) => None,
            (Some(request_id), Some(action), Some(resources), Some(save)) => {
                let resources: Vec<String> = serde_json::from_str(&resources)
                    .map_err(|_| StoreError::InvalidData("invalid pending permission resources"))?;
                let save: Vec<String> = serde_json::from_str(&save).map_err(|_| {
                    StoreError::InvalidData("invalid pending permission save rules")
                })?;
                Some(PendingPermission {
                    request_id,
                    action,
                    resources,
                    save,
                })
            }
            _ => {
                return Err(StoreError::InvalidData(
                    "incomplete pending permission context",
                ));
            }
        };
        if is_permission_action_kind(&self.kind) != permission.is_some() {
            return Err(StoreError::InvalidData(
                "pending permission context does not match action kind",
            ));
        }
        Ok(PendingAction {
            key: self.key,
            kind: self.kind,
            chat_id: self.chat_id,
            from_id,
            session_id: self.session_id,
            prompt_text: self.prompt_text,
            message_id: self.message_id,
            permission,
            created_at: self.created_at,
            expires_at: self.expires_at,
            consumed_at: self.consumed_at,
        })
    }
}

struct RawQueuedPromptRow {
    id: i64,
    chat_id: i64,
    session_id: String,
    prompt_text: String,
    prompt_message_id: String,
    priority: i64,
    created_at: i64,
}

impl RawQueuedPromptRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            chat_id: row.get(1)?,
            session_id: row.get(2)?,
            prompt_text: row.get(3)?,
            prompt_message_id: row.get(4)?,
            priority: row.get(5)?,
            created_at: row.get(6)?,
        })
    }

    fn into_prompt(self) -> Result<QueuedPrompt, StoreError> {
        Ok(QueuedPrompt {
            id: self.id,
            chat_id: self.chat_id,
            session_id: self.session_id,
            prompt_text: self.prompt_text,
            prompt_message_id: self.prompt_message_id,
            priority: self.priority,
            created_at: self.created_at,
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

fn validate_non_blank(message: &'static str, value: &str) -> Result<(), StoreError> {
    if value.trim().is_empty() {
        Err(StoreError::InvalidInput(message))
    } else {
        Ok(())
    }
}

fn is_unique_violation(error: &rusqlite::Error) -> bool {
    matches!(
        error,
        rusqlite::Error::SqliteFailure(ffi_error, _)
            if ffi_error.code == rusqlite::ffi::ErrorCode::ConstraintViolation
                && matches!(
                    ffi_error.extended_code.get(),
                    rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
                        | rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY
                )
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
