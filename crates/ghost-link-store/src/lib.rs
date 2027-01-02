//! SQLite persistence and migrations for GhostLink.
//!
//! Phase 2.1b added the durable `inbox` table (schema v1), Phase 2.3a added
//! `chat_state` and `runs` (schema v2), Phase 2.3c added `pending_actions`
//! and `queued_prompts` (schema v3), Phase 3.1 extended `pending_actions`
//! with Telegram message IDs and permission request context (schema v4), and
//! Phase 3.2 adds durable form state (`pending_forms`) plus form pending
//! actions (schema v5), Phase 3.4a adds the per-chat selected trusted project
//! name to `chat_state` (schema v6), Phase 4.2 adds the durable outbound
//! Telegram `outbox` (schema v7), Phase 4.3a adds `runtime_state` (schema v8)
//! for small non-content runtime markers such as the last successful poll
//! time, and Issue #33 adds nullable attachment metadata JSON columns to
//! `inbox`, `pending_actions`, and `queued_prompts` (schema v9), and Issue
//! #109 adds chat modes, session aliases, and session-aware bridge cursors
//! (schema v10), all with stepwise in-place migrations that preserve existing
//! rows. File-backed migrations to schema v10 require a verified pre-migration
//! backup at `<db_path>.pre-v10.bak` (mode `0600`); in-memory stores skip that
//! file backup because they have no persistent file to preserve.
//! Content in the outbox is stored at rest only while pending/in-flight and is
//! scrubbed when an item reaches a terminal state. Attachment columns store
//! only safe metadata (kind, file_id, MIME, size, duration for voice, sanitized
//! filename); raw image/PDF/audio bytes, extracted text, transcripts, base64
//! payloads, and captions are never stored in them.
//! The store is synchronous and opens database files with
//! restrictive `0600` permissions on Unix; the daemon creates the parent state
//! directory with mode `0700`.

use std::collections::{BTreeMap, HashSet};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghost_link_core::{
    AcceptedUpdate, ImageAttachment, ImageMime, MAX_ALBUM_BYTES, MAX_ALBUM_IMAGES,
    MAX_IMAGE_REPORTED_FILE_SIZE, MediaAttachment, PDF_MIME, PdfAttachment, RunStatus, VOICE_MIME,
    VoiceAttachment, is_valid_project_name_arg, is_valid_session_id,
};
use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Current SQLite schema version stored in `PRAGMA user_version`.
pub const SCHEMA_VERSION: i64 = 10;

/// Suffix appended to a database path for the verified pre-v10 migration backup.
pub const PRE_V10_BACKUP_SUFFIX: &str = ".pre-v10.bak";

/// Kind value for pending actions that offer Queue / Interrupt-and-send choice.
pub const PENDING_ACTION_KIND_BUSY_CHOICE: &str = "busy_choice";
/// Kind value for the initial permission request (Once / Always / Deny).
pub const PENDING_ACTION_KIND_PERMISSION_CHOICE: &str = "permission_choice";
/// Kind value for the Always-rule confirmation (Confirm always / Deny).
pub const PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM: &str = "permission_always_confirm";
/// Kind value for a form field prompt (option buttons / Cancel / free text).
pub const PENDING_ACTION_KIND_FORM_CHOICE: &str = "form_choice";
/// Kind value for a stale-message confirmation (Send anyway / Discard).
pub const PENDING_ACTION_KIND_STALE_MESSAGE: &str = "stale_message";
/// Runtime-state key storing the last successful Telegram poll time (Unix seconds).
pub const RUNTIME_STATE_LAST_POLL_AT: &str = "last_poll_at";
/// Runtime-state key storing the daemon lifecycle marker (`0` running/unclean,
/// `1` clean shutdown).
pub const RUNTIME_STATE_CLEAN_SHUTDOWN: &str = "clean_shutdown";
/// Runtime-state key storing the current/last daemon start time (Unix milliseconds).
pub const RUNTIME_STATE_LAST_STARTED_AT: &str = "last_started_at";

/// How long SQLite waits for a competing writer before returning `SQLITE_BUSY`.
const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

const MAX_ALIAS_BYTES: usize = 32;
const MAX_CURSOR_MESSAGE_ID_BYTES: usize = 255;

/// Returns the deterministic pre-v10 migration backup path for a database path.
pub fn pre_v10_backup_path(db_path: &Path) -> PathBuf {
    let mut path = db_path.as_os_str().to_os_string();
    path.push(PRE_V10_BACKUP_SUFFIX);
    PathBuf::from(path)
}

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

const SCHEMA_V5: &str = r"
ALTER TABLE pending_actions ADD COLUMN form_id TEXT NULL;

CREATE INDEX pending_actions_form_id
    ON pending_actions(form_id);

CREATE UNIQUE INDEX pending_actions_one_active_form
    ON pending_actions(form_id)
    WHERE form_id IS NOT NULL AND consumed_at IS NULL;

CREATE TABLE pending_forms (
    form_id TEXT PRIMARY KEY,
    session_id TEXT NOT NULL,
    chat_id INTEGER NOT NULL,
    from_id INTEGER NOT NULL,
    title TEXT NOT NULL,
    fields_json TEXT NOT NULL,
    current_field INTEGER NOT NULL DEFAULT 0,
    answers_json TEXT NOT NULL DEFAULT '{}',
    status TEXT NOT NULL CHECK(status IN ('active','submitting','settled','cancelled')),
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    settled_at INTEGER NULL,
    message_id INTEGER NULL
);

CREATE INDEX pending_forms_session
    ON pending_forms(session_id);

CREATE INDEX pending_forms_expires_at
    ON pending_forms(expires_at);
";

const SCHEMA_V6: &str = r"
ALTER TABLE chat_state ADD COLUMN project_name TEXT NULL;
";

const SCHEMA_V7: &str = r"
CREATE TABLE outbox (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    chat_id INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('text','html','document')),
    payload BLOB NULL,
    fallback_payload BLOB NULL,
    parse_mode TEXT NULL,
    filename TEXT NULL,
    caption TEXT NULL,
    purpose TEXT NOT NULL CHECK(purpose IN ('notification','final_answer','run_notice')),
    run_id INTEGER NULL,
    dedupe_key TEXT NULL UNIQUE,
    status TEXT NOT NULL CHECK(status IN ('pending','sending','done','failed','superseded')),
    attempts INTEGER NOT NULL DEFAULT 0 CHECK(attempts >= 0),
    next_attempt_at INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    sent_message_id INTEGER NULL,
    last_error_kind TEXT NULL,
    CHECK (
        (status IN ('pending','sending') AND payload IS NOT NULL AND length(payload) > 0)
        OR (
            status IN ('done','failed','superseded')
            AND payload IS NULL
            AND fallback_payload IS NULL
            AND parse_mode IS NULL
            AND filename IS NULL
            AND caption IS NULL
        )
    )
);

CREATE INDEX outbox_pending_fifo
    ON outbox(status, id);

CREATE INDEX outbox_run
    ON outbox(run_id, purpose, status);
";

const SCHEMA_V8: &str = r"
CREATE TABLE runtime_state (
    key TEXT PRIMARY KEY,
    value INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
);
";

const SCHEMA_V9: &str = r"
ALTER TABLE inbox ADD COLUMN attachment_json TEXT NULL;
ALTER TABLE pending_actions ADD COLUMN attachment_json TEXT NULL;
ALTER TABLE queued_prompts ADD COLUMN attachment_json TEXT NULL;
";

const SCHEMA_V10: &str = r"
CREATE TABLE chat_settings (
    chat_id INTEGER PRIMARY KEY,
    mode TEXT NOT NULL DEFAULT 'pult' CHECK(mode IN ('pult','bridge')),
    updated_at INTEGER NOT NULL
);

CREATE TABLE session_aliases (
    id INTEGER PRIMARY KEY,
    chat_id INTEGER NOT NULL,
    project_name TEXT NOT NULL,
    session_id TEXT NOT NULL,
    alias TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    UNIQUE(chat_id, alias),
    UNIQUE(chat_id, session_id)
);

CREATE TABLE bridge_cursors (
    chat_id INTEGER NOT NULL,
    session_id TEXT NOT NULL,
    last_message_id TEXT,
    last_created INTEGER,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY(chat_id, session_id)
);
";

const ATTACHMENT_JSON_VERSION: u32 = 2;
const MAX_ATTACHMENT_JSON_BYTES: usize = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredAttachment {
    kind: String,
    file_id: String,
    mime: String,
    #[serde(default)]
    file_size: Option<u64>,
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    duration_secs: Option<u32>,
}

impl Serialize for StoredAttachment {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        if self.kind == "voice" {
            let Some(duration_secs) = self.duration_secs else {
                return Err(serde::ser::Error::custom(
                    "voice attachment metadata requires duration_secs",
                ));
            };
            #[derive(Serialize)]
            struct Voice<'a> {
                kind: &'a str,
                file_id: &'a str,
                mime: &'a str,
                file_size: Option<u64>,
                duration_secs: u32,
            }
            Voice {
                kind: &self.kind,
                file_id: &self.file_id,
                mime: &self.mime,
                file_size: self.file_size,
                duration_secs,
            }
            .serialize(serializer)
        } else {
            #[derive(Serialize)]
            struct ImageOrPdf<'a> {
                kind: &'a str,
                file_id: &'a str,
                mime: &'a str,
                file_size: Option<u64>,
                file_name: &'a Option<String>,
            }
            ImageOrPdf {
                kind: &self.kind,
                file_id: &self.file_id,
                mime: &self.mime,
                file_size: self.file_size,
                file_name: &self.file_name,
            }
            .serialize(serializer)
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredAttachmentList {
    version: u32,
    attachments: Vec<StoredAttachment>,
}

fn encode_attachments(attachments: &[MediaAttachment]) -> Result<Option<String>, StoreError> {
    if attachments.is_empty() {
        return Ok(None);
    }
    if attachments.len() > MAX_ALBUM_IMAGES {
        return Err(StoreError::InvalidInput(
            "too many attachment metadata items",
        ));
    }
    let single_only_count = attachments
        .iter()
        .filter(|attachment| {
            matches!(
                attachment,
                MediaAttachment::Pdf(_) | MediaAttachment::Voice(_)
            )
        })
        .count();
    if single_only_count > 0 && attachments.len() != 1 {
        return Err(StoreError::InvalidInput(
            "PDF and voice attachments are single-item only",
        ));
    }
    let mut stored = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        if !attachment.is_valid() {
            return Err(StoreError::InvalidInput("invalid attachment metadata"));
        }
        match attachment {
            MediaAttachment::Image(image) => stored.push(StoredAttachment {
                kind: "image".to_owned(),
                file_id: image.file_id.clone(),
                mime: image.mime.as_str().to_owned(),
                file_size: image.file_size,
                file_name: image.file_name.clone(),
                duration_secs: None,
            }),
            MediaAttachment::Pdf(pdf) => stored.push(StoredAttachment {
                kind: "pdf".to_owned(),
                file_id: pdf.file_id.clone(),
                mime: PDF_MIME.to_owned(),
                file_size: pdf.file_size,
                file_name: pdf.file_name.clone(),
                duration_secs: None,
            }),
            MediaAttachment::Voice(voice) => stored.push(StoredAttachment {
                kind: "voice".to_owned(),
                file_id: voice.file_id.clone(),
                mime: VOICE_MIME.to_owned(),
                file_size: voice.file_size,
                file_name: None,
                duration_secs: Some(voice.duration_secs),
            }),
        }
    }
    if attachments.len() > 1 {
        let mut total_reported: u64 = 0;
        for attachment in attachments {
            total_reported =
                total_reported.saturating_add(attachment.as_image().file_size.unwrap_or_default());
        }
        if total_reported > MAX_ALBUM_BYTES {
            return Err(StoreError::InvalidInput(
                "attachment metadata exceeds album size limit",
            ));
        }
    }
    let list = StoredAttachmentList {
        version: ATTACHMENT_JSON_VERSION,
        attachments: stored,
    };
    serde_json::to_string(&list)
        .map(Some)
        .map_err(|_| StoreError::InvalidInput("invalid attachment metadata"))
}

fn decode_stored_attachment(stored: StoredAttachment) -> Result<MediaAttachment, StoreError> {
    match stored.kind.as_str() {
        "image" => {
            if stored.duration_secs.is_some() {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            let mime = ImageMime::parse(&stored.mime)
                .ok_or(StoreError::InvalidData("invalid attachment MIME type"))?;
            let attachment = ImageAttachment {
                file_id: stored.file_id,
                mime,
                file_size: stored.file_size,
                file_name: stored.file_name,
            };
            if !attachment.is_valid() {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            if attachment
                .file_size
                .is_some_and(|size| size > MAX_IMAGE_REPORTED_FILE_SIZE)
            {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            Ok(MediaAttachment::Image(attachment))
        }
        "pdf" => {
            if stored.mime != PDF_MIME || stored.duration_secs.is_some() {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            let attachment = PdfAttachment {
                file_id: stored.file_id,
                file_size: stored.file_size,
                file_name: stored.file_name,
            };
            if !attachment.is_valid() {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            Ok(MediaAttachment::Pdf(attachment))
        }
        "voice" => {
            if stored.mime != VOICE_MIME || stored.file_name.is_some() {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            let Some(duration_secs) = stored.duration_secs else {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            };
            let attachment = VoiceAttachment {
                file_id: stored.file_id,
                file_size: stored.file_size,
                duration_secs,
            };
            if !attachment.is_valid() {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            Ok(MediaAttachment::Voice(attachment))
        }
        _ => Err(StoreError::InvalidData("unsupported attachment kind")),
    }
}

fn decode_attachments(raw: Option<String>) -> Result<Vec<MediaAttachment>, StoreError> {
    let Some(raw) = raw else {
        return Ok(Vec::new());
    };
    if raw.len() > MAX_ATTACHMENT_JSON_BYTES {
        return Err(StoreError::InvalidData("invalid attachment metadata"));
    }
    let lower = raw.to_ascii_lowercase();
    if lower.contains("\"data:") || lower.contains("base64") {
        return Err(StoreError::InvalidData("invalid attachment metadata"));
    }
    let value: serde_json::Value = serde_json::from_str(&raw)
        .map_err(|_| StoreError::InvalidData("invalid attachment metadata"))?;
    let is_v2 = value
        .as_object()
        .is_some_and(|object| object.contains_key("version") || object.contains_key("attachments"));
    if is_v2 {
        let list: StoredAttachmentList = serde_json::from_value(value)
            .map_err(|_| StoreError::InvalidData("invalid attachment metadata"))?;
        if list.version != ATTACHMENT_JSON_VERSION
            || list.attachments.is_empty()
            || list.attachments.len() > MAX_ALBUM_IMAGES
        {
            return Err(StoreError::InvalidData("invalid attachment metadata"));
        }
        let mut attachments = Vec::with_capacity(list.attachments.len());
        for stored in list.attachments {
            attachments.push(decode_stored_attachment(stored)?);
        }
        if attachments.len() > 1 {
            if attachments.iter().any(|attachment| {
                matches!(
                    attachment,
                    MediaAttachment::Pdf(_) | MediaAttachment::Voice(_)
                )
            }) {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
            let mut total_reported: u64 = 0;
            for attachment in &attachments {
                total_reported = total_reported
                    .saturating_add(attachment.as_image().file_size.unwrap_or_default());
            }
            if total_reported > MAX_ALBUM_BYTES {
                return Err(StoreError::InvalidData("invalid attachment metadata"));
            }
        }
        Ok(attachments)
    } else {
        let stored: StoredAttachment = serde_json::from_value(value)
            .map_err(|_| StoreError::InvalidData("invalid attachment metadata"))?;
        Ok(vec![decode_stored_attachment(stored)?])
    }
}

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
    /// A pending form with the same form ID already exists.
    #[error("a pending form with this ID already exists")]
    PendingFormExists,
    /// Creating or verifying the mandatory pre-v10 migration backup failed.
    #[error("pre-migration backup failed: {0}")]
    MigrationBackup(&'static str),
    /// Post-migration verification failed and the migration was rolled back.
    #[error("schema migration verification failed: {0}")]
    MigrationVerification(&'static str),
}

/// Per-chat operating mode for the single-poller architecture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ChatMode {
    /// Telegram control-panel mode (the default for missing rows and new chats).
    #[default]
    Pult,
    /// Bridge mode that forwards allowlisted chat messages to OpenCode.
    Bridge,
}

impl ChatMode {
    /// SQLite/wire string value for this mode.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pult => "pult",
            Self::Bridge => "bridge",
        }
    }

    /// Parses a stored mode string, rejecting anything other than `pult`/`bridge`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidData`] for an unsupported mode string.
    pub fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "pult" => Ok(Self::Pult),
            "bridge" => Ok(Self::Bridge),
            _ => Err(StoreError::InvalidData("unknown chat mode")),
        }
    }
}

/// A stored per-chat session alias.
///
/// Only safe metadata is stored: trusted project name, validated session ID,
/// validated lowercase alias, and timestamps. Filesystem paths and message
/// content are never stored in aliases.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionAlias {
    /// Auto-incrementing alias row identifier.
    pub id: i64,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Trusted project configuration key (not a filesystem path).
    pub project_name: String,
    /// Validated OpenCode session ID.
    pub session_id: String,
    /// Validated lowercase alias (`[a-z0-9][a-z0-9_-]{0,31}`).
    pub alias: String,
    /// Unix timestamp (seconds) when the alias row was created.
    pub created_at: i64,
}

/// A stored session-aware reverse-mirror cursor for one chat/session pair.
///
/// Only safe IDs and timestamps are stored; message content, bytes, base64,
/// and filesystem paths are never stored in cursors.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeCursor {
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Validated OpenCode session ID.
    pub session_id: String,
    /// Optional last mirrored OpenCode message ID (bounded non-whitespace).
    pub last_message_id: Option<String>,
    /// Optional last mirrored message creation timestamp (non-negative).
    pub last_created: Option<i64>,
    /// Unix timestamp (seconds) when the cursor row was last updated.
    pub updated_at: i64,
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
    /// Safe metadata for supported image attachments; empty when absent.
    pub attachments: Vec<MediaAttachment>,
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
            .field("attachments", &self.attachments)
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
    /// Safe metadata for supported image attachments; empty when absent.
    pub attachments: Vec<MediaAttachment>,
}

impl NewInboxEntry {
    /// Builds a new inbox row from an admitted update.
    ///
    /// `received_at` is a Unix timestamp in seconds supplied by the caller.
    /// Supported image attachment metadata is copied; the unsupported-media
    /// marker carries no metadata and is stored as `None`.
    pub fn from_accepted(accepted: &AcceptedUpdate, received_at: i64) -> Self {
        Self {
            update_id: accepted.update_id(),
            from_id: accepted.from_id(),
            chat_id: accepted.chat_id(),
            text: accepted.text().map(str::to_owned),
            message_date: accepted.message_date(),
            received_at,
            attachments: accepted.stored_attachments(),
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
            .field("attachments", &self.attachments)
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

/// Lifecycle status of a durable pending form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormStatus {
    /// Waiting for the current field to be answered.
    Active,
    /// All fields were answered and the single `reply_form` call was claimed.
    Submitting,
    /// Answered locally; retained only for duplicate-event detection.
    Settled,
    /// Cancelled by the user, expiry, run finalization, or OpenCode events.
    Cancelled,
}

impl FormStatus {
    /// SQLite/wire string value for this status.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Submitting => "submitting",
            Self::Settled => "settled",
            Self::Cancelled => "cancelled",
        }
    }

    fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "active" => Ok(Self::Active),
            "submitting" => Ok(Self::Submitting),
            "settled" => Ok(Self::Settled),
            "cancelled" => Ok(Self::Cancelled),
            _ => Err(StoreError::InvalidData("unknown form status")),
        }
    }

    const fn is_terminal(self) -> bool {
        matches!(self, Self::Settled | Self::Cancelled)
    }
}

/// One selectable option stored with a pending form field.
///
/// The manual [`fmt::Debug`] implementation redacts the value, label, and
/// description because they are untrusted form content.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingFormOption {
    /// Option value submitted in the answer map.
    pub value: String,
    /// Option label shown in the Telegram UI.
    pub label: String,
    /// Optional option description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl fmt::Debug for PendingFormOption {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingFormOption")
            .field("value", &"[REDACTED]")
            .field("label", &"[REDACTED]")
            .field(
                "description",
                &self.description.as_ref().map(|_| "[REDACTED]"),
            )
            .finish()
    }
}

/// One field stored with a pending form.
///
/// The manual [`fmt::Debug`] implementation redacts the field title and
/// description; option content is redacted by [`PendingFormOption`].
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingFormField {
    /// Field key used in the answer map.
    pub key: String,
    /// Human-readable field title.
    pub title: String,
    /// Optional field description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Field type reported by OpenCode.
    #[serde(rename = "type")]
    pub kind: String,
    /// Selectable options.
    #[serde(default)]
    pub options: Vec<PendingFormOption>,
    /// Whether free-form text is allowed in addition to options.
    #[serde(default)]
    pub custom: bool,
}

impl fmt::Debug for PendingFormField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingFormField")
            .field("key", &self.key)
            .field("title", &"[REDACTED]")
            .field(
                "description",
                &self.description.as_ref().map(|_| "[REDACTED]"),
            )
            .field("kind", &self.kind)
            .field("options", &self.options)
            .field("custom", &self.custom)
            .finish()
    }
}

/// A new pending form to persist.
///
/// The manual [`fmt::Debug`] implementation redacts the title, fields, and
/// option content.
#[derive(Clone, PartialEq, Eq)]
pub struct NewPendingForm {
    /// OpenCode form ID.
    pub form_id: String,
    /// OpenCode session ID the form belongs to.
    pub session_id: String,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Numeric Telegram sender identifier the form is bound to.
    pub from_id: u64,
    /// Form title.
    pub title: String,
    /// Form fields in question order.
    pub fields: Vec<PendingFormField>,
    /// Unix timestamp (seconds) when the form was created.
    pub created_at: i64,
    /// Unix timestamp (seconds) after which the form expires.
    pub expires_at: i64,
}

impl fmt::Debug for NewPendingForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewPendingForm")
            .field("form_id", &self.form_id)
            .field("session_id", &self.session_id)
            .field("chat_id", &self.chat_id)
            .field("from_id", &self.from_id)
            .field("title", &"[REDACTED]")
            .field("fields", &"[REDACTED]")
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .finish()
    }
}

/// A durable pending form row.
///
/// The manual [`fmt::Debug`] implementation redacts the title, fields, and
/// answers. Terminal rows have their content cleared in SQLite and are kept
/// only for duplicate-event detection.
#[derive(Clone, PartialEq)]
pub struct PendingForm {
    /// OpenCode form ID.
    pub form_id: String,
    /// OpenCode session ID the form belongs to.
    pub session_id: String,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Numeric Telegram sender identifier the form is bound to.
    pub from_id: u64,
    /// Form title.
    pub title: String,
    /// Form fields in question order.
    pub fields: Vec<PendingFormField>,
    /// Index of the current field.
    pub current_field: usize,
    /// Answers accumulated so far, keyed by field key.
    pub answers: BTreeMap<String, serde_json::Value>,
    /// Lifecycle status.
    pub status: FormStatus,
    /// Unix timestamp (seconds) when the form was created.
    pub created_at: i64,
    /// Unix timestamp (seconds) after which the form expires.
    pub expires_at: i64,
    /// Unix timestamp (seconds) when the form was settled or cancelled.
    pub settled_at: Option<i64>,
    /// Telegram message ID of the latest form prompt carrying a keyboard.
    pub message_id: Option<i64>,
}

impl fmt::Debug for PendingForm {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PendingForm")
            .field("form_id", &self.form_id)
            .field("session_id", &self.session_id)
            .field("chat_id", &self.chat_id)
            .field("from_id", &self.from_id)
            .field("title", &"[REDACTED]")
            .field("fields", &"[REDACTED]")
            .field("current_field", &self.current_field)
            .field("answers", &"[REDACTED]")
            .field("status", &self.status)
            .field("created_at", &self.created_at)
            .field("expires_at", &self.expires_at)
            .field("settled_at", &self.settled_at)
            .field("message_id", &self.message_id)
            .finish()
    }
}

/// A form atomically claimed for cancellation or expiry.
#[derive(Debug, Clone, PartialEq)]
pub struct ClaimedForm {
    /// The claimed form with content cleared from memory and SQLite.
    pub form: PendingForm,
    /// All pending form actions consumed by the claim.
    pub actions: Vec<PendingAction>,
}

/// Forms and pending actions atomically invalidated for an event or session.
#[derive(Debug, Clone, PartialEq)]
pub struct FormInvalidation {
    /// Forms transitioned to a terminal state by this invalidation.
    pub forms: Vec<PendingForm>,
    /// All pending form actions consumed by this invalidation.
    pub actions: Vec<PendingAction>,
}

/// Outcome of atomically answering a form option callback.
#[derive(Debug, Clone, PartialEq)]
pub enum FormOptionOutcome {
    /// The option was recorded for a non-final field; a fresh pending action
    /// for the next field was inserted in the same transaction.
    Advanced {
        /// Updated form state with the next current field.
        form: PendingForm,
        /// The consumed current-field action (for keyboard cleanup).
        consumed_actions: Vec<PendingAction>,
        /// Key of the newly inserted pending action for the next field.
        next_action_key: String,
    },
    /// The final field was answered; the form is now `submitting` and the
    /// complete answer map is returned for the single `reply_form` call.
    Submit {
        /// Form with all accumulated answers and status `Submitting`.
        form: PendingForm,
        /// Pending actions consumed while claiming the submission.
        consumed_actions: Vec<PendingAction>,
    },
    /// Missing, consumed, wrong-kind, wrong-user/chat, wrong-session, or
    /// out-of-range option. No state was mutated.
    Unavailable,
    /// The pending action or form TTL elapsed; nothing was consumed.
    Expired,
}

/// Outcome of atomically routing a plain-text message to an active form.
#[derive(Debug, Clone, PartialEq)]
pub enum FormTextOutcome {
    /// The text answer was recorded for a non-final field and a next action
    /// was inserted in the same transaction.
    Advanced {
        /// Updated form state with the next current field.
        form: PendingForm,
        /// Current-field actions consumed while recording the answer.
        consumed_actions: Vec<PendingAction>,
        /// Key of the newly inserted pending action for the next field.
        next_action_key: String,
    },
    /// The final field was answered with text; the form is now `submitting`.
    Submit {
        /// Form with all accumulated answers and status `Submitting`.
        form: PendingForm,
        /// Pending actions consumed while claiming the submission.
        consumed_actions: Vec<PendingAction>,
    },
    /// The active form's current field does not accept free text; the message
    /// must not become a prompt or busy choice.
    OptionOnly {
        /// Form ID of the active option-only field.
        form_id: String,
    },
    /// No active form is bound to this session/chat/user.
    NoActiveForm,
    /// The active form's TTL elapsed; nothing was mutated.
    Expired {
        /// Expired form ID.
        form_id: String,
        /// Session ID of the expired form.
        session_id: String,
    },
}

/// Outcome of atomically claiming a form cancellation from a callback key.
#[derive(Debug, Clone, PartialEq)]
pub enum FormCancelOutcome {
    /// The form and all its action keys were claimed for cancellation.
    Claimed(Box<ClaimedForm>),
    /// Missing, consumed, wrong-kind, wrong-user/chat, or non-active form.
    Unavailable,
    /// The action or form TTL elapsed; nothing was consumed.
    Expired,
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
    /// Form ID for form pending actions.
    pub form_id: Option<String>,
    /// Safe attachment metadata list held until the user chooses an action.
    pub attachments: Vec<MediaAttachment>,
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
            .field("form_id", &self.form_id)
            .field("attachments", &self.attachments)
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
    /// Form ID for form pending actions.
    pub form_id: Option<String>,
    /// Safe attachment metadata list held until the user chooses an action.
    pub attachments: Vec<MediaAttachment>,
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
            .field("form_id", &self.form_id)
            .field("attachments", &self.attachments)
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
    /// Safe attachment metadata list for a queued media prompt.
    pub attachments: Vec<MediaAttachment>,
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
            .field("attachments", &self.attachments)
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
    /// Safe attachment metadata list for a queued media prompt.
    pub attachments: Vec<MediaAttachment>,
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
            .field("attachments", &self.attachments)
            .finish()
    }
}

/// Maximum payload size accepted for one outbox item (50 MiB).
pub const MAX_OUTBOX_PAYLOAD_BYTES: usize = 50 * 1024 * 1024;

/// Delivery format of an outbox item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxKind {
    /// Plain text sent with `sendMessage` (no `parse_mode`).
    Text,
    /// Telegram HTML sent with `sendMessage` and `parse_mode=HTML`.
    Html,
    /// Binary/document upload sent with `sendDocument`.
    Document,
}

impl OutboxKind {
    /// SQLite/wire string value for this kind.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Html => "html",
            Self::Document => "document",
        }
    }

    fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "text" => Ok(Self::Text),
            "html" => Ok(Self::Html),
            "document" => Ok(Self::Document),
            _ => Err(StoreError::InvalidData("unknown outbox kind")),
        }
    }
}

/// Why an outbox item exists; controls run finalization semantics.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxPurpose {
    /// Standalone informational text/notice (control replies, warnings).
    Notification,
    /// Final agent answer for a run; its terminal state finalizes the run.
    FinalAnswer,
    /// Terminal run notice (failure/abort) whose delivery gates starting the
    /// next queued prompt.
    RunNotice,
}

impl OutboxPurpose {
    /// SQLite/wire string value for this purpose.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Notification => "notification",
            Self::FinalAnswer => "final_answer",
            Self::RunNotice => "run_notice",
        }
    }

    fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "notification" => Ok(Self::Notification),
            "final_answer" => Ok(Self::FinalAnswer),
            "run_notice" => Ok(Self::RunNotice),
            _ => Err(StoreError::InvalidData("unknown outbox purpose")),
        }
    }
}

/// Lifecycle status of an outbox row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutboxStatus {
    /// Waiting to be claimed for delivery at or after `next_attempt_at`.
    Pending,
    /// Claimed by the single worker and currently being sent.
    Sending,
    /// Accepted by Telegram; payload/fallback content has been scrubbed.
    Done,
    /// Permanently failed (non-retryable error or exhausted fallback path).
    Failed,
    /// A long document was replaced atomically by chunked fallback rows.
    Superseded,
}

impl OutboxStatus {
    /// SQLite/wire string value for this status.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Sending => "sending",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Superseded => "superseded",
        }
    }

    fn parse(value: &str) -> Result<Self, StoreError> {
        match value {
            "pending" => Ok(Self::Pending),
            "sending" => Ok(Self::Sending),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "superseded" => Ok(Self::Superseded),
            _ => Err(StoreError::InvalidData("unknown outbox status")),
        }
    }

    /// Returns true for terminal statuses whose payload is scrubbed.
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Superseded)
    }
}

/// A new outbound Telegram message to persist in the durable outbox.
///
/// Content bytes, fallback text, captions, and filenames are redacted by the
/// manual [`fmt::Debug`] implementation. Timestamps are Unix milliseconds.
#[derive(Clone, PartialEq, Eq)]
pub struct NewOutboxMessage {
    /// Positive numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Delivery format.
    pub kind: OutboxKind,
    /// Current payload bytes: UTF-8 text/HTML for text kinds, raw bytes for a
    /// document.
    pub payload: Vec<u8>,
    /// Plain-text fallback for an HTML chunk or Markdown fallback for a long
    /// document.
    pub fallback_payload: Option<Vec<u8>>,
    /// Parse mode for HTML (or an explicit document caption mode).
    pub parse_mode: Option<String>,
    /// Simple filename required for document items.
    pub filename: Option<String>,
    /// Optional document caption.
    pub caption: Option<String>,
    /// Outbox purpose.
    pub purpose: OutboxPurpose,
    /// Run identifier for `final_answer` and `run_notice` items.
    pub run_id: Option<i64>,
    /// Optional unique idempotency key.
    pub dedupe_key: Option<String>,
    /// Creation time and initial `next_attempt_at`, Unix milliseconds.
    pub created_at: i64,
}

impl NewOutboxMessage {
    /// Builds a plain text notification item.
    pub fn text(chat_id: i64, text: impl Into<String>, created_at: i64) -> Self {
        Self {
            chat_id,
            kind: OutboxKind::Text,
            payload: text.into().into_bytes(),
            fallback_payload: None,
            parse_mode: None,
            filename: None,
            caption: None,
            purpose: OutboxPurpose::Notification,
            run_id: None,
            dedupe_key: None,
            created_at,
        }
    }

    /// Builds an HTML final-answer chunk with its plain-text fallback.
    pub fn html(
        chat_id: i64,
        html: impl Into<String>,
        fallback_plain: impl Into<String>,
        created_at: i64,
    ) -> Self {
        Self {
            chat_id,
            kind: OutboxKind::Html,
            payload: html.into().into_bytes(),
            fallback_payload: Some(fallback_plain.into().into_bytes()),
            parse_mode: Some("HTML".to_owned()),
            filename: None,
            caption: None,
            purpose: OutboxPurpose::Notification,
            run_id: None,
            dedupe_key: None,
            created_at,
        }
    }

    /// Builds a document item, optionally with a plain-text fallback.
    pub fn document(
        chat_id: i64,
        filename: impl Into<String>,
        bytes: Vec<u8>,
        caption: Option<&str>,
        fallback_plain: Option<&str>,
        created_at: i64,
    ) -> Self {
        Self {
            chat_id,
            kind: OutboxKind::Document,
            payload: bytes,
            fallback_payload: fallback_plain.map(|text| text.as_bytes().to_vec()),
            parse_mode: None,
            filename: Some(filename.into()),
            caption: caption.map(str::to_owned),
            purpose: OutboxPurpose::Notification,
            run_id: None,
            dedupe_key: None,
            created_at,
        }
    }

    /// Sets a unique idempotency key.
    pub fn with_dedupe_key(mut self, key: impl Into<String>) -> Self {
        self.dedupe_key = Some(key.into());
        self
    }

    /// Marks this item as a run's final answer with a run ID and dedupe key.
    pub fn as_final_answer(mut self, run_id: i64, dedupe_key: impl Into<String>) -> Self {
        self.purpose = OutboxPurpose::FinalAnswer;
        self.run_id = Some(run_id);
        self.dedupe_key = Some(dedupe_key.into());
        self
    }

    /// Marks this item as a terminal run notice with a run ID and dedupe key.
    pub fn as_run_notice(mut self, run_id: i64, dedupe_key: impl Into<String>) -> Self {
        self.purpose = OutboxPurpose::RunNotice;
        self.run_id = Some(run_id);
        self.dedupe_key = Some(dedupe_key.into());
        self
    }
}

impl fmt::Debug for NewOutboxMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewOutboxMessage")
            .field("chat_id", &self.chat_id)
            .field("kind", &self.kind)
            .field("payload", &"[REDACTED]")
            .field(
                "fallback_payload",
                &self.fallback_payload.as_ref().map(|_| "[REDACTED]"),
            )
            .field("parse_mode", &self.parse_mode)
            .field("filename", &self.filename.as_ref().map(|_| "[REDACTED]"))
            .field("caption", &self.caption.as_ref().map(|_| "[REDACTED]"))
            .field("purpose", &self.purpose)
            .field("run_id", &self.run_id)
            .field("dedupe_key", &self.dedupe_key)
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// A durable outbox row as stored in SQLite.
///
/// Payload/fallback/caption/filename fields are redacted by the manual
/// [`fmt::Debug`] implementation. Terminal rows have their payloads cleared in
/// SQLite and expose `None` while retaining minimal metadata for dedupe and
/// diagnostics.
#[derive(Clone, PartialEq, Eq)]
pub struct OutboxItem {
    /// Auto-incrementing outbox row identifier; also defines global FIFO order.
    pub id: i64,
    /// Numeric Telegram private-chat identifier.
    pub chat_id: i64,
    /// Delivery format.
    pub kind: OutboxKind,
    /// Current payload bytes (present only while pending/sending).
    pub payload: Option<Vec<u8>>,
    /// Fallback payload bytes (present only while pending/sending).
    pub fallback_payload: Option<Vec<u8>>,
    /// Parse mode for HTML/documents.
    pub parse_mode: Option<String>,
    /// Document filename.
    pub filename: Option<String>,
    /// Document caption.
    pub caption: Option<String>,
    /// Outbox purpose.
    pub purpose: OutboxPurpose,
    /// Run identifier for final answers/run notices.
    pub run_id: Option<i64>,
    /// Unique idempotency key, retained after terminal states.
    pub dedupe_key: Option<String>,
    /// Current lifecycle status.
    pub status: OutboxStatus,
    /// Number of delivery attempts claimed so far.
    pub attempts: u32,
    /// Earliest next attempt time, Unix milliseconds.
    pub next_attempt_at: i64,
    /// Creation time, Unix milliseconds.
    pub created_at: i64,
    /// Last update time, Unix milliseconds.
    pub updated_at: i64,
    /// Telegram message ID when known (optional).
    pub sent_message_id: Option<i64>,
    /// Static error/fallback marker from the last failed or retried attempt.
    pub last_error_kind: Option<String>,
}

impl fmt::Debug for OutboxItem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OutboxItem")
            .field("id", &self.id)
            .field("chat_id", &self.chat_id)
            .field("kind", &self.kind)
            .field("payload", &self.payload.as_ref().map(|_| "[REDACTED]"))
            .field(
                "fallback_payload",
                &self.fallback_payload.as_ref().map(|_| "[REDACTED]"),
            )
            .field("parse_mode", &self.parse_mode)
            .field("filename", &self.filename.as_ref().map(|_| "[REDACTED]"))
            .field("caption", &self.caption.as_ref().map(|_| "[REDACTED]"))
            .field("purpose", &self.purpose)
            .field("run_id", &self.run_id)
            .field("dedupe_key", &self.dedupe_key)
            .field("status", &self.status)
            .field("attempts", &self.attempts)
            .field("next_attempt_at", &self.next_attempt_at)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .field("sent_message_id", &self.sent_message_id)
            .field("last_error_kind", &self.last_error_kind)
            .finish()
    }
}

/// Result of enqueueing one outbox item with optional dedupe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxEnqueue {
    /// Stored item (the existing item when deduplicated).
    pub item: OutboxItem,
    /// Whether a new row was inserted.
    pub inserted: bool,
}

/// Per-status outbox row counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutboxCounts {
    /// Pending rows.
    pub pending: usize,
    /// In-flight sending rows.
    pub sending: usize,
    /// Delivered rows.
    pub done: usize,
    /// Permanently failed rows.
    pub failed: usize,
    /// Rows superseded by chunked fallback.
    pub superseded: usize,
}

impl OutboxCounts {
    /// Total number of outbox rows across all statuses.
    pub const fn total(self) -> usize {
        self.pending + self.sending + self.done + self.failed + self.superseded
    }
}

/// Aggregate state of a run's `final_answer` outbox rows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutboxRunState {
    /// Pending final-answer rows.
    pub pending: usize,
    /// Sending final-answer rows.
    pub sending: usize,
    /// Delivered final-answer rows.
    pub done: usize,
    /// Permanently failed final-answer rows.
    pub failed: usize,
    /// Superseded final-answer rows (replaced by fallback chunks).
    pub superseded: usize,
}

impl OutboxRunState {
    /// Returns true when no final-answer rows exist for the run.
    pub const fn is_empty(self) -> bool {
        self.pending == 0
            && self.sending == 0
            && self.done == 0
            && self.failed == 0
            && self.superseded == 0
    }

    /// Returns true while any final-answer row is pending or in flight.
    pub const fn has_active(self) -> bool {
        self.pending > 0 || self.sending > 0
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
        Self::from_connection(conn, Some(path))
    }

    /// Opens a new in-memory SQLite database with the current schema.
    ///
    /// Intended for tests and short-lived tools; nothing is persisted.
    /// In-memory databases have no persistent file to back up, so the
    /// file-backed pre-v10 migration backup requirement does not apply.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if pragmas or migrations fail.
    pub fn open_in_memory() -> Result<Self, StoreError> {
        let conn = Connection::open_in_memory().map_err(StoreError::Open)?;
        Self::from_connection(conn, None)
    }

    fn from_connection(conn: Connection, path: Option<&Path>) -> Result<Self, StoreError> {
        let mut store = Self { conn };
        store.initialize(path)?;
        Ok(store)
    }

    fn initialize(&mut self, path: Option<&Path>) -> Result<(), StoreError> {
        self.conn
            .busy_timeout(BUSY_TIMEOUT)
            .map_err(StoreError::Initialize)?;
        self.conn
            .pragma_update(None, "foreign_keys", "ON")
            .map_err(StoreError::Initialize)?;
        // Overwrite freed payload cells when outbox rows are scrubbed so
        // terminal content is not left behind in free SQLite pages.
        self.conn
            .pragma_update(None, "secure_delete", "ON")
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
            let pre_snapshot = if version > 0 {
                let snapshot = read_table_snapshot(&self.conn).map_err(StoreError::Initialize)?;
                if let Some(path) = path {
                    prepare_pre_v10_backup(path, &self.conn, version, &snapshot)?;
                }
                snapshot
            } else {
                BTreeMap::new()
            };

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
            if version < 5 {
                transaction
                    .execute_batch(SCHEMA_V5)
                    .map_err(StoreError::Initialize)?;
            }
            if version < 6 {
                transaction
                    .execute_batch(SCHEMA_V6)
                    .map_err(StoreError::Initialize)?;
            }
            if version < 7 {
                transaction
                    .execute_batch(SCHEMA_V7)
                    .map_err(StoreError::Initialize)?;
            }
            if version < 8 {
                transaction
                    .execute_batch(SCHEMA_V8)
                    .map_err(StoreError::Initialize)?;
            }
            if version < 9 {
                transaction
                    .execute_batch(SCHEMA_V9)
                    .map_err(StoreError::Initialize)?;
            }
            if version < 10 {
                transaction
                    .execute_batch(SCHEMA_V10)
                    .map_err(StoreError::Initialize)?;
            }
            verify_migration_post_checks(&transaction, &pre_snapshot)?;
            transaction
                .pragma_update(None, "user_version", SCHEMA_VERSION)
                .map_err(StoreError::Initialize)?;
            transaction.commit().map_err(StoreError::Initialize)?;
        }

        Ok(())
    }

    /// Reads one small non-content runtime state value by key.
    ///
    /// Runtime state holds numeric markers such as the last successful poll
    /// timestamp; message and prompt content must never be stored here.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an empty or malformed key, or
    /// [`StoreError::Read`] if the query fails.
    pub fn get_runtime_state(&self, key: &str) -> Result<Option<i64>, StoreError> {
        validate_runtime_state_key(key)?;
        self.conn
            .query_row(
                "SELECT value FROM runtime_state WHERE key = ?1",
                [key],
                |row| row.get::<_, i64>(0),
            )
            .optional()
            .map_err(StoreError::Read)
    }

    /// Stores or replaces one small non-content runtime state value by key.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an empty or malformed key, or
    /// [`StoreError::Write`] if the upsert fails.
    pub fn set_runtime_state(&self, key: &str, value: i64) -> Result<(), StoreError> {
        validate_runtime_state_key(key)?;
        let updated_at = unix_now();
        self.conn
            .execute(
                "INSERT INTO runtime_state (key, value, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                     value = excluded.value,
                     updated_at = excluded.updated_at",
                params![key, value, updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(())
    }

    /// Returns the per-chat operating mode, defaulting to [`ChatMode::Pult`]
    /// when no row exists or for new chats.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a non-positive chat ID,
    /// [`StoreError::InvalidData`] when the stored mode is not `pult`/`bridge`,
    /// or [`StoreError::Read`] if the query fails.
    pub fn get_mode(&self, chat_id: i64) -> Result<ChatMode, StoreError> {
        validate_chat_id(chat_id)?;
        let raw: Option<String> = self
            .conn
            .query_row(
                "SELECT mode FROM chat_settings WHERE chat_id = ?1",
                [chat_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::Read)?;
        match raw {
            Some(value) => ChatMode::parse(&value),
            None => Ok(ChatMode::Pult),
        }
    }

    /// Stores or replaces the per-chat operating mode with a fresh timestamp.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a non-positive chat ID, or
    /// [`StoreError::Write`] if the upsert fails.
    pub fn set_mode(&self, chat_id: i64, mode: ChatMode) -> Result<(), StoreError> {
        validate_chat_id(chat_id)?;
        let updated_at = unix_now();
        self.conn
            .execute(
                "INSERT INTO chat_settings (chat_id, mode, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(chat_id) DO UPDATE SET
                     mode = excluded.mode,
                     updated_at = excluded.updated_at",
                params![chat_id, mode.as_str(), updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(())
    }

    /// Creates or replaces a session alias for `(chat_id, session_id)`.
    ///
    /// Semantics are deterministic: the same `(chat_id, project_name,
    /// session_id, alias)` tuple is idempotent and returns the existing row
    /// unchanged; replacing an alias for the same session in the same project
    /// updates the alias while preserving the row ID and `created_at`; an alias
    /// already assigned to another session in the chat is rejected; moving a
    /// session to a different project is rejected (no silent cross-project
    /// moves). Aliases are unique per chat, so another chat may reuse the same
    /// alias. Projects are validated trusted config keys, not paths.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a non-positive chat ID,
    /// invalid project name, invalid session ID, invalid alias, alias
    /// collision, or cross-project move; [`StoreError::InvalidData`] if an
    /// existing stored alias row is corrupt; or [`StoreError`] if the
    /// transaction fails.
    pub fn upsert_alias(
        &self,
        chat_id: i64,
        project_name: &str,
        session_id: &str,
        alias: &str,
    ) -> Result<SessionAlias, StoreError> {
        validate_chat_id(chat_id)?;
        validate_alias_project_name(project_name)?;
        validate_alias_session_id(session_id)?;
        validate_alias(alias)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let existing = transaction
            .query_row(
                "SELECT id, chat_id, project_name, session_id, alias, created_at
                 FROM session_aliases
                 WHERE chat_id = ?1 AND session_id = ?2",
                params![chat_id, session_id],
                session_alias_from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        if let Some(existing) = existing {
            validate_stored_alias(&existing)?;
            if existing.project_name != project_name {
                return Err(StoreError::InvalidInput(
                    "alias cannot move a session across projects",
                ));
            }
            let owner: Option<String> = transaction
                .query_row(
                    "SELECT session_id FROM session_aliases
                     WHERE chat_id = ?1 AND alias = ?2",
                    params![chat_id, alias],
                    |row| row.get(0),
                )
                .optional()
                .map_err(StoreError::Read)?;
            if owner.as_deref().is_some_and(|owner| owner != session_id) {
                return Err(StoreError::InvalidInput(
                    "alias is already assigned to another session",
                ));
            }
            if existing.alias == alias {
                transaction.commit().map_err(StoreError::Write)?;
                return Ok(existing);
            }
            let changed = transaction
                .execute(
                    "UPDATE session_aliases SET alias = ?3
                     WHERE chat_id = ?1 AND session_id = ?2",
                    params![chat_id, session_id, alias],
                )
                .map_err(StoreError::Write)?;
            if changed != 1 {
                return Err(StoreError::Write(rusqlite::Error::QueryReturnedNoRows));
            }
            transaction.commit().map_err(StoreError::Write)?;
            return Ok(SessionAlias {
                alias: alias.to_owned(),
                ..existing
            });
        }

        let owner: Option<String> = transaction
            .query_row(
                "SELECT session_id FROM session_aliases
                 WHERE chat_id = ?1 AND alias = ?2",
                params![chat_id, alias],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::Read)?;
        if owner.is_some() {
            return Err(StoreError::InvalidInput(
                "alias is already assigned to another session",
            ));
        }
        let created_at = unix_now();
        let inserted = transaction
            .execute(
                "INSERT INTO session_aliases
                     (chat_id, project_name, session_id, alias, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![chat_id, project_name, session_id, alias, created_at],
            )
            .map_err(|error| {
                if is_unique_violation(&error) {
                    StoreError::InvalidInput("alias is already assigned in this chat")
                } else {
                    StoreError::Write(error)
                }
            })?;
        if inserted != 1 {
            return Err(StoreError::Write(rusqlite::Error::QueryReturnedNoRows));
        }
        let id = transaction.last_insert_rowid();
        transaction.commit().map_err(StoreError::Write)?;
        Ok(SessionAlias {
            id,
            chat_id,
            project_name: project_name.to_owned(),
            session_id: session_id.to_owned(),
            alias: alias.to_owned(),
            created_at,
        })
    }

    /// Sets a session alias with the same semantics as [`Self::upsert_alias`].
    ///
    /// # Errors
    ///
    /// See [`Self::upsert_alias`].
    pub fn set_alias(
        &self,
        chat_id: i64,
        project_name: &str,
        session_id: &str,
        alias: &str,
    ) -> Result<SessionAlias, StoreError> {
        self.upsert_alias(chat_id, project_name, session_id, alias)
    }

    /// Resolves an alias scoped to one chat and trusted project to a session ID.
    ///
    /// Cross-chat and cross-project lookups fail closed by returning `Ok(None)`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for invalid inputs,
    /// [`StoreError::InvalidData`] if the stored row is corrupt, or
    /// [`StoreError`] if the query fails.
    pub fn resolve_alias(
        &self,
        chat_id: i64,
        project_name: &str,
        alias: &str,
    ) -> Result<Option<String>, StoreError> {
        validate_chat_id(chat_id)?;
        validate_alias_project_name(project_name)?;
        validate_alias(alias)?;
        let stored = self
            .conn
            .query_row(
                "SELECT id, chat_id, project_name, session_id, alias, created_at
                 FROM session_aliases
                 WHERE chat_id = ?1 AND project_name = ?2 AND alias = ?3",
                params![chat_id, project_name, alias],
                session_alias_from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        match stored {
            Some(alias) => {
                validate_stored_alias(&alias)?;
                Ok(Some(alias.session_id))
            }
            None => Ok(None),
        }
    }

    /// Lists all session aliases for a chat, sorted by alias then row ID.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a non-positive chat ID,
    /// [`StoreError::InvalidData`] if any stored row is corrupt, or
    /// [`StoreError`] if the query fails.
    pub fn list_aliases(&self, chat_id: i64) -> Result<Vec<SessionAlias>, StoreError> {
        validate_chat_id(chat_id)?;
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, chat_id, project_name, session_id, alias, created_at
                 FROM session_aliases
                 WHERE chat_id = ?1
                 ORDER BY alias ASC, id ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement.query([chat_id]).map_err(StoreError::Read)?;
        let mut aliases = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            let alias = session_alias_from_row(row).map_err(StoreError::Read)?;
            validate_stored_alias(&alias)?;
            aliases.push(alias);
        }
        Ok(aliases)
    }

    /// Deletes one alias for a chat and returns whether a row was removed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for invalid inputs, or
    /// [`StoreError::Write`] if the delete fails.
    pub fn delete_alias(&self, chat_id: i64, alias: &str) -> Result<bool, StoreError> {
        validate_chat_id(chat_id)?;
        validate_alias(alias)?;
        let changed = self
            .conn
            .execute(
                "DELETE FROM session_aliases WHERE chat_id = ?1 AND alias = ?2",
                params![chat_id, alias],
            )
            .map_err(StoreError::Write)?;
        Ok(changed > 0)
    }

    /// Deletes the alias assigned to a chat session and returns whether a row
    /// was removed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for invalid inputs, or
    /// [`StoreError::Write`] if the delete fails.
    pub fn delete_alias_for_session(
        &self,
        chat_id: i64,
        session_id: &str,
    ) -> Result<bool, StoreError> {
        validate_chat_id(chat_id)?;
        validate_alias_session_id(session_id)?;
        let changed = self
            .conn
            .execute(
                "DELETE FROM session_aliases WHERE chat_id = ?1 AND session_id = ?2",
                params![chat_id, session_id],
            )
            .map_err(StoreError::Write)?;
        Ok(changed > 0)
    }

    /// Reads the reverse-mirror cursor for one `(chat_id, session_id)` pair.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for invalid inputs,
    /// [`StoreError::InvalidData`] if stored cursor values are corrupt, or
    /// [`StoreError::Read`] if the query fails.
    pub fn get_cursor(
        &self,
        chat_id: i64,
        session_id: &str,
    ) -> Result<Option<BridgeCursor>, StoreError> {
        validate_chat_id(chat_id)?;
        validate_alias_session_id(session_id)?;
        let raw = self
            .conn
            .query_row(
                "SELECT chat_id, session_id, last_message_id, last_created, updated_at
                 FROM bridge_cursors
                 WHERE chat_id = ?1 AND session_id = ?2",
                params![chat_id, session_id],
                |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<String>>(2)?,
                        row.get::<_, Option<i64>>(3)?,
                        row.get::<_, i64>(4)?,
                    ))
                },
            )
            .optional()
            .map_err(StoreError::Read)?;
        let Some((stored_chat_id, stored_session_id, last_message_id, last_created, updated_at)) =
            raw
        else {
            return Ok(None);
        };
        let cursor = BridgeCursor {
            chat_id: stored_chat_id,
            session_id: stored_session_id,
            last_message_id,
            last_created,
            updated_at,
        };
        validate_stored_cursor(&cursor)?;
        Ok(Some(cursor))
    }

    /// Inserts or updates the reverse-mirror cursor for one `(chat_id,
    /// session_id)` pair with a fresh `updated_at` timestamp.
    ///
    /// Cursors are isolated by both chat and session: the same session in
    /// another chat, and another session in the same chat, have separate rows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a non-positive chat ID,
    /// invalid session ID, invalid message ID, or negative `last_created`, or
    /// [`StoreError::Write`] if the upsert fails.
    pub fn upsert_cursor(
        &self,
        chat_id: i64,
        session_id: &str,
        last_message_id: Option<&str>,
        last_created: Option<i64>,
    ) -> Result<BridgeCursor, StoreError> {
        validate_chat_id(chat_id)?;
        validate_alias_session_id(session_id)?;
        if let Some(message_id) = last_message_id {
            validate_cursor_message_id(message_id)?;
        }
        validate_cursor_last_created(last_created)?;
        let updated_at = unix_now();
        self.conn
            .execute(
                "INSERT INTO bridge_cursors
                     (chat_id, session_id, last_message_id, last_created, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(chat_id, session_id) DO UPDATE SET
                     last_message_id = excluded.last_message_id,
                     last_created = excluded.last_created,
                     updated_at = excluded.updated_at",
                params![
                    chat_id,
                    session_id,
                    last_message_id,
                    last_created,
                    updated_at
                ],
            )
            .map_err(StoreError::Write)?;
        Ok(BridgeCursor {
            chat_id,
            session_id: session_id.to_owned(),
            last_message_id: last_message_id.map(str::to_owned),
            last_created,
            updated_at,
        })
    }

    /// Sets a cursor with the same semantics as [`Self::upsert_cursor`].
    ///
    /// # Errors
    ///
    /// See [`Self::upsert_cursor`].
    pub fn set_cursor(
        &self,
        chat_id: i64,
        session_id: &str,
        last_message_id: Option<&str>,
        last_created: Option<i64>,
    ) -> Result<BridgeCursor, StoreError> {
        self.upsert_cursor(chat_id, session_id, last_message_id, last_created)
    }

    /// Deletes the cursor for one `(chat_id, session_id)` pair and returns
    /// whether a row was removed.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for invalid inputs, or
    /// [`StoreError::Write`] if the delete fails.
    pub fn delete_cursor(&self, chat_id: i64, session_id: &str) -> Result<bool, StoreError> {
        validate_chat_id(chat_id)?;
        validate_alias_session_id(session_id)?;
        let changed = self
            .conn
            .execute(
                "DELETE FROM bridge_cursors WHERE chat_id = ?1 AND session_id = ?2",
                params![chat_id, session_id],
            )
            .map_err(StoreError::Write)?;
        Ok(changed > 0)
    }

    /// Resets (deletes) a cursor for one `(chat_id, session_id)` pair.
    ///
    /// # Errors
    ///
    /// See [`Self::delete_cursor`].
    pub fn reset_cursor(&self, chat_id: i64, session_id: &str) -> Result<bool, StoreError> {
        self.delete_cursor(chat_id, session_id)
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
        let attachment_json = encode_attachments(&entry.attachments)?;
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
                    updated_at,
                    attachment_json
                ) VALUES (?1, ?2, ?3, ?4, ?5, 'received', ?6, ?6, ?7)",
                params![
                    entry.update_id,
                    from_id,
                    entry.chat_id,
                    entry.text.as_deref(),
                    entry.message_date,
                    entry.received_at,
                    attachment_json,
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

    /// Atomically transitions all listed inbox rows from `received` to
    /// `dispatching`.
    ///
    /// Returns `true` only when every row was updated; if any row is missing
    /// or not in `received`, the transaction is rolled back and `false` is
    /// returned.
    pub fn mark_dispatching_batch(&self, update_ids: &[i64]) -> Result<bool, StoreError> {
        if update_ids.is_empty() {
            return Ok(false);
        }
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let updated_at = unix_now();
        for update_id in update_ids {
            let changed = transaction
                .execute(
                    "UPDATE inbox
                     SET status = 'dispatching', updated_at = ?2
                     WHERE update_id = ?1 AND status = 'received'",
                    params![update_id, updated_at],
                )
                .map_err(StoreError::Write)?;
            if changed != 1 {
                return Ok(false);
            }
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(true)
    }

    /// Atomically transitions all listed inbox rows from `dispatching` to
    /// `done`.
    ///
    /// Returns `true` only when every row was updated; if any row is missing
    /// or not in `dispatching`, the transaction is rolled back and `false` is
    /// returned.
    pub fn mark_done_batch(&self, update_ids: &[i64]) -> Result<bool, StoreError> {
        if update_ids.is_empty() {
            return Ok(false);
        }
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let updated_at = unix_now();
        for update_id in update_ids {
            let changed = transaction
                .execute(
                    "UPDATE inbox
                     SET status = 'done', updated_at = ?2
                     WHERE update_id = ?1 AND status = 'dispatching'",
                    params![update_id, updated_at],
                )
                .map_err(StoreError::Write)?;
            if changed != 1 {
                return Ok(false);
            }
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(true)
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
                        received_at, updated_at, attachment_json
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
                        received_at, updated_at, attachment_json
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
                attachment_json: row.get(8).map_err(StoreError::Read)?,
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

    /// Returns the explicitly selected trusted project name for a chat, if set.
    ///
    /// Returns `Ok(None)` when the chat has no row or `project_name` is
    /// `NULL`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails.
    pub fn get_project(&self, chat_id: i64) -> Result<Option<String>, StoreError> {
        self.conn
            .query_row(
                "SELECT project_name FROM chat_state
                 WHERE chat_id = ?1 AND project_name IS NOT NULL",
                [chat_id],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(StoreError::Read)
    }

    /// Stores or replaces the selected trusted project name for a chat.
    ///
    /// This preserves any existing session mapping for the chat. Project names
    /// are bounded and must not contain whitespace or control characters.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank, overlong, or
    /// whitespace/control-containing project name, or [`StoreError`] if the
    /// upsert fails.
    pub fn set_project(&self, chat_id: i64, project_name: &str) -> Result<(), StoreError> {
        validate_project_name(project_name)?;
        let updated_at = unix_now();
        self.conn
            .execute(
                "INSERT INTO chat_state (chat_id, project_name, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(chat_id) DO UPDATE SET
                     project_name = excluded.project_name,
                     updated_at = excluded.updated_at",
                params![chat_id, project_name, updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(())
    }

    /// Stores the selected trusted project name and clears the session mapping
    /// for a chat in one atomic statement.
    ///
    /// Used when switching projects so the next `/new` or prompt creates a
    /// session in the newly selected trusted project.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an invalid project name, or
    /// [`StoreError`] if the upsert fails.
    pub fn set_project_and_clear_session(
        &self,
        chat_id: i64,
        project_name: &str,
    ) -> Result<(), StoreError> {
        validate_project_name(project_name)?;
        let updated_at = unix_now();
        self.conn
            .execute(
                "INSERT INTO chat_state (chat_id, project_name, session_id, updated_at)
                 VALUES (?1, ?2, NULL, ?3)
                 ON CONFLICT(chat_id) DO UPDATE SET
                     project_name = excluded.project_name,
                     session_id = NULL,
                     updated_at = excluded.updated_at",
                params![chat_id, project_name, updated_at],
            )
            .map_err(StoreError::Write)?;
        Ok(())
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
            if action.form_id.is_some() {
                return Err(StoreError::InvalidInput(
                    "permission pending action must not carry form context",
                ));
            }
            if !action.attachments.is_empty() {
                return Err(StoreError::InvalidInput(
                    "permission pending action must not carry attachment metadata",
                ));
            }
        } else if is_form_action_kind(&action.kind) {
            if action.permission.is_some() {
                return Err(StoreError::InvalidInput(
                    "form pending action must not carry permission context",
                ));
            }
            let Some(form_id) = action.form_id.as_deref() else {
                return Err(StoreError::InvalidInput(
                    "form pending action requires form ID",
                ));
            };
            validate_non_blank("form ID must not be empty", form_id)?;
            if action.session_id.is_none() {
                return Err(StoreError::InvalidInput(
                    "form pending action requires session ID",
                ));
            }
            if !action.prompt_text.is_empty() {
                return Err(StoreError::InvalidInput(
                    "form pending action must not carry prompt text",
                ));
            }
            if !action.attachments.is_empty() {
                return Err(StoreError::InvalidInput(
                    "form pending action must not carry attachment metadata",
                ));
            }
        } else {
            if action.permission.is_some() {
                return Err(StoreError::InvalidInput(
                    "only permission pending actions may carry permission context",
                ));
            }
            if action.form_id.is_some() {
                return Err(StoreError::InvalidInput(
                    "only form pending actions may carry form context",
                ));
            }
            if !action.attachments.is_empty() {
                for attachment in &action.attachments {
                    if !attachment.is_valid() {
                        return Err(StoreError::InvalidInput("invalid attachment metadata"));
                    }
                }
            } else {
                validate_non_blank(
                    "pending action prompt text must not be empty",
                    &action.prompt_text,
                )?;
            }
        }
        let attachment_json = encode_attachments(&action.attachments)?;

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
                 permission_save,
                 form_id,
                 attachment_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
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
                action.form_id.as_deref(),
                attachment_json,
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
                form_id: action.form_id.clone(),
                attachments: action.attachments.clone(),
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
                                permission_resources, permission_save, form_id, attachment_json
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
                            permission_save, form_id, attachment_json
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
                            permission_save, form_id, attachment_json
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

    /// Atomically consumes one unconsumed permission action when it belongs to
    /// `session_id`, without touching any other session, kind, or sibling.
    ///
    /// Used during server-confirmation reconciliation when OpenCode no longer
    /// reports a pending request. Busy-choice, form, and stale actions are
    /// never affected. Returns the consumed action when this call performed
    /// the transition, or `None` when it was already consumed, missing, or not
    /// a permission action for the given session.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank key or session ID, or
    /// [`StoreError`] if the transaction, read, or update fails or stored data
    /// is invalid.
    pub fn invalidate_pending_permission_action_for_session(
        &self,
        key: &str,
        session_id: &str,
        now: i64,
    ) -> Result<Option<PendingAction>, StoreError> {
        validate_non_blank("pending action key must not be empty", key)?;
        validate_session_id(session_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut action) = load_pending_action(&transaction, key)? else {
            return Ok(None);
        };
        if action.consumed_at.is_some()
            || !is_permission_action_kind(&action.kind)
            || action.session_id.as_deref() != Some(session_id)
        {
            return Ok(None);
        }
        let changed = transaction
            .execute(
                "UPDATE pending_actions
                 SET consumed_at = ?3
                 WHERE key = ?1
                   AND session_id = ?2
                   AND consumed_at IS NULL
                   AND kind IN ('permission_choice', 'permission_always_confirm')",
                params![key, session_id, now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        transaction.commit().map_err(StoreError::Write)?;
        action.consumed_at = Some(now);
        Ok(Some(action))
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
                        permission_save, form_id, attachment_json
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

    /// Lists all unconsumed stale-message confirmation actions ordered by
    /// creation.
    ///
    /// Used during reconciliation to clear expired stale confirmations;
    /// unexpired actions remain persisted and confirmable until their TTL.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn list_unconsumed_stale_message_actions(&self) -> Result<Vec<PendingAction>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
                        created_at, expires_at, consumed_at, message_id,
                        permission_request_id, permission_action, permission_resources,
                        permission_save, form_id, attachment_json
                 FROM pending_actions
                 WHERE consumed_at IS NULL
                   AND kind = ?1
                 ORDER BY created_at ASC, key ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement
            .query([PENDING_ACTION_KIND_STALE_MESSAGE])
            .map_err(StoreError::Read)?;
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

    /// Atomically claims an expired stale-message confirmation action by key.
    ///
    /// Only unconsumed `stale_message` actions whose TTL has elapsed
    /// (`expires_at <= now`) are consumed; busy, permission, and form actions
    /// are never touched.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the transaction, read, or update fails or
    /// stored data is invalid.
    pub fn claim_expired_stale_message_action(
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
            || action.kind != PENDING_ACTION_KIND_STALE_MESSAGE
            || action.expires_at > now
        {
            return Ok(None);
        }
        let changed = transaction
            .execute(
                "UPDATE pending_actions
                 SET consumed_at = ?2
                 WHERE key = ?1
                   AND kind = ?3
                   AND consumed_at IS NULL
                   AND expires_at <= ?2",
                params![key, now, PENDING_ACTION_KIND_STALE_MESSAGE],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        transaction.commit().map_err(StoreError::Write)?;
        action.consumed_at = Some(now);
        Ok(Some(action))
    }

    /// Inserts a new durable pending form.
    ///
    /// Form IDs are unique across active and terminal rows so redelivered
    /// `form.created` events never create duplicate UI or actions. Title,
    /// field, option, and answer content are never included in errors or
    /// `Debug` output.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for blank IDs or invalid/duplicate
    /// field keys, [`StoreError::SenderIdOutOfRange`] when `from_id` does not
    /// fit SQLite's signed integer range, [`StoreError::PendingFormExists`]
    /// when the form ID is already known, or [`StoreError`] if the insert
    /// fails.
    pub fn create_pending_form(&self, form: &NewPendingForm) -> Result<PendingForm, StoreError> {
        validate_non_blank("form ID must not be empty", &form.form_id)?;
        validate_session_id(&form.session_id)?;
        let mut seen_keys = HashSet::new();
        for field in &form.fields {
            validate_non_blank("form field key must not be empty", &field.key)?;
            if !seen_keys.insert(field.key.as_str()) {
                return Err(StoreError::InvalidInput("form field keys must be unique"));
            }
        }
        let from_id = i64::try_from(form.from_id).map_err(|_| StoreError::SenderIdOutOfRange)?;
        let fields_json = serde_json::to_string(&form.fields)
            .map_err(|_| StoreError::InvalidInput("invalid form fields"))?;
        let inserted = self.conn.execute(
            "INSERT INTO pending_forms (
                 form_id,
                 session_id,
                 chat_id,
                 from_id,
                 title,
                 fields_json,
                 current_field,
                 answers_json,
                 status,
                 created_at,
                 expires_at,
                 settled_at,
                 message_id
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, '{}', 'active', ?7, ?8, NULL, NULL)",
            params![
                form.form_id,
                form.session_id,
                form.chat_id,
                from_id,
                form.title,
                fields_json,
                form.created_at,
                form.expires_at,
            ],
        );
        match inserted {
            Ok(_) => Ok(PendingForm {
                form_id: form.form_id.clone(),
                session_id: form.session_id.clone(),
                chat_id: form.chat_id,
                from_id: form.from_id,
                title: form.title.clone(),
                fields: form.fields.clone(),
                current_field: 0,
                answers: BTreeMap::new(),
                status: FormStatus::Active,
                created_at: form.created_at,
                expires_at: form.expires_at,
                settled_at: None,
                message_id: None,
            }),
            Err(error) if is_unique_violation(&error) => Err(StoreError::PendingFormExists),
            Err(error) => Err(StoreError::Write(error)),
        }
    }

    /// Returns one pending form by ID (active or terminal), if present.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank form ID, or
    /// [`StoreError`] if the query fails or stored data is invalid.
    pub fn get_pending_form(&self, form_id: &str) -> Result<Option<PendingForm>, StoreError> {
        validate_non_blank("form ID must not be empty", form_id)?;
        load_pending_form(&self.conn, form_id)
    }

    /// Stores the Telegram message ID of the latest prompt carrying a form
    /// keyboard.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank form ID or
    /// non-positive message ID, or [`StoreError`] if the update fails.
    pub fn set_pending_form_message_id(
        &self,
        form_id: &str,
        message_id: i64,
    ) -> Result<bool, StoreError> {
        validate_non_blank("form ID must not be empty", form_id)?;
        if message_id <= 0 {
            return Err(StoreError::InvalidInput(
                "pending form message ID must be positive",
            ));
        }
        let changed = self
            .conn
            .execute(
                "UPDATE pending_forms SET message_id = ?2 WHERE form_id = ?1",
                params![form_id, message_id],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Lists all active forms ordered by creation time and form ID.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn list_active_forms(&self) -> Result<Vec<PendingForm>, StoreError> {
        self.list_forms_by_status(FormStatus::Active)
    }

    /// Lists all forms claimed for submission (`submitting`), ordered by
    /// creation time and form ID.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn list_submitting_forms(&self) -> Result<Vec<PendingForm>, StoreError> {
        self.list_forms_by_status(FormStatus::Submitting)
    }

    fn list_forms_by_status(&self, status: FormStatus) -> Result<Vec<PendingForm>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT form_id, session_id, chat_id, from_id, title, fields_json,
                        current_field, answers_json, status, created_at, expires_at,
                        settled_at, message_id
                 FROM pending_forms
                 WHERE status = ?1
                 ORDER BY created_at ASC, form_id ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement
            .query([status.as_str()])
            .map_err(StoreError::Read)?;
        let mut forms = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            forms.push(
                RawPendingFormRow::from_row(row)
                    .map_err(StoreError::Read)?
                    .into_form()?,
            );
        }
        Ok(forms)
    }

    /// Lists all unconsumed form pending actions ordered by creation time and
    /// key. Busy-choice and permission actions are excluded.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query fails or stored data is invalid.
    pub fn list_unconsumed_form_actions(&self) -> Result<Vec<PendingAction>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
                        created_at, expires_at, consumed_at, message_id,
                        permission_request_id, permission_action, permission_resources,
                        permission_save, form_id, attachment_json
                 FROM pending_actions
                 WHERE consumed_at IS NULL
                   AND kind = 'form_choice'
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

    /// Returns the active pending action for a form, if any.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank form ID, or
    /// [`StoreError`] if the query fails or stored data is invalid.
    pub fn active_form_action(&self, form_id: &str) -> Result<Option<PendingAction>, StoreError> {
        validate_non_blank("form ID must not be empty", form_id)?;
        let raw = self
            .conn
            .query_row(
                "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
                        created_at, expires_at, consumed_at, message_id,
                        permission_request_id, permission_action, permission_resources,
                        permission_save, form_id, attachment_json
                 FROM pending_actions
                 WHERE form_id = ?1
                   AND kind = 'form_choice'
                   AND consumed_at IS NULL
                 ORDER BY created_at ASC, key ASC
                 LIMIT 1",
                [form_id],
                RawPendingActionRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        raw.map(RawPendingActionRow::into_action).transpose()
    }

    /// Atomically records an option answer for the current form field.
    ///
    /// The callback action key must be unconsumed, unexpired, bound to the
    /// form `from_id`/`chat_id`/`session_id`, and carry kind `form_choice`.
    /// The option index is validated against the current field's stored
    /// options, so forged indices cannot answer a field or consume its action.
    /// For a non-final field the answer is stored and a fresh next-field
    /// action with `new_action_key` is inserted in the same transaction; for
    /// the final field the form moves to `submitting`, its stored content is
    /// cleared, and the complete answers are returned for one `reply_form`
    /// call.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank `new_action_key`,
    /// [`StoreError::SenderIdOutOfRange`] if the stored sender does not fit,
    /// or [`StoreError`] if the transaction fails or stored data is invalid.
    #[allow(clippy::too_many_arguments)]
    pub fn answer_form_option_by_key(
        &self,
        key: &str,
        from_id: u64,
        chat_id: i64,
        option_index: usize,
        new_action_key: &str,
        new_expires_at: i64,
        now: i64,
    ) -> Result<FormOptionOutcome, StoreError> {
        validate_non_blank("next form action key must not be empty", new_action_key)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut action) = load_pending_action(&transaction, key)? else {
            return Ok(FormOptionOutcome::Unavailable);
        };
        if action.kind != PENDING_ACTION_KIND_FORM_CHOICE
            || action.from_id != from_id
            || action.chat_id != chat_id
            || action.consumed_at.is_some()
        {
            return Ok(FormOptionOutcome::Unavailable);
        }
        if action.expires_at <= now {
            return Ok(FormOptionOutcome::Expired);
        }
        let Some(form_id) = action.form_id.clone() else {
            return Err(StoreError::InvalidData(
                "form pending action has no form ID",
            ));
        };
        let Some(mut form) = load_pending_form(&transaction, &form_id)? else {
            return Ok(FormOptionOutcome::Unavailable);
        };
        if form.status != FormStatus::Active
            || form.chat_id != chat_id
            || form.from_id != from_id
            || action.session_id.as_deref() != Some(form.session_id.as_str())
        {
            return Ok(FormOptionOutcome::Unavailable);
        }
        if form.expires_at <= now {
            return Ok(FormOptionOutcome::Expired);
        }
        let Some(field) = form.fields.get(form.current_field).cloned() else {
            return Ok(FormOptionOutcome::Unavailable);
        };
        let Some(option) = field.options.get(option_index) else {
            return Ok(FormOptionOutcome::Unavailable);
        };
        let value = serde_json::Value::String(option.value.clone());
        form.answers.insert(field.key.clone(), value);
        consume_form_action(&transaction, &mut action, now)?;
        let consumed_actions = vec![action];
        match record_form_answer(
            &transaction,
            form,
            consumed_actions,
            new_action_key,
            new_expires_at,
            now,
        )? {
            RecordedFormAnswer::Advanced {
                form,
                consumed_actions,
                next_action_key,
            } => {
                transaction.commit().map_err(StoreError::Write)?;
                Ok(FormOptionOutcome::Advanced {
                    form,
                    consumed_actions,
                    next_action_key,
                })
            }
            RecordedFormAnswer::Submit {
                form,
                consumed_actions,
            } => {
                transaction.commit().map_err(StoreError::Write)?;
                Ok(FormOptionOutcome::Submit {
                    form,
                    consumed_actions,
                })
            }
        }
    }

    /// Atomically records a plain-text answer for the active form field.
    ///
    /// The active form is selected by `session_id`, `chat_id`, and `from_id`
    /// and must be in `active` status and unexpired. If the current field has
    /// options and `custom` is false, nothing is mutated and
    /// [`FormTextOutcome::OptionOnly`] is returned so callers can remind the
    /// user instead of creating a prompt. Otherwise all active actions for the
    /// form are consumed, the text is stored for the field, and the form
    /// either advances with a new action or moves to `submitting` with its
    /// complete answers.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, text, or
    /// `new_action_key`, [`StoreError::SenderIdOutOfRange`] if `from_id` does
    /// not fit, or [`StoreError`] if the transaction fails or stored data is
    /// invalid.
    #[allow(clippy::too_many_arguments)]
    pub fn answer_form_text(
        &self,
        session_id: &str,
        chat_id: i64,
        from_id: u64,
        text: &str,
        new_action_key: &str,
        new_expires_at: i64,
        now: i64,
    ) -> Result<FormTextOutcome, StoreError> {
        validate_session_id(session_id)?;
        validate_non_blank("form answer text must not be empty", text)?;
        validate_non_blank("next form action key must not be empty", new_action_key)?;
        let from_id_i64 = i64::try_from(from_id).map_err(|_| StoreError::SenderIdOutOfRange)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let raw = transaction
            .query_row(
                "SELECT form_id, session_id, chat_id, from_id, title, fields_json,
                        current_field, answers_json, status, created_at, expires_at,
                        settled_at, message_id
                 FROM pending_forms
                 WHERE session_id = ?1
                   AND chat_id = ?2
                   AND from_id = ?3
                   AND status = 'active'
                 ORDER BY created_at ASC, form_id ASC
                 LIMIT 1",
                params![session_id, chat_id, from_id_i64],
                RawPendingFormRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        let Some(raw) = raw else {
            return Ok(FormTextOutcome::NoActiveForm);
        };
        let mut form = raw.into_form()?;
        if form.expires_at <= now {
            return Ok(FormTextOutcome::Expired {
                form_id: form.form_id.clone(),
                session_id: form.session_id.clone(),
            });
        }
        let Some(field) = form.fields.get(form.current_field).cloned() else {
            return Ok(FormTextOutcome::OptionOnly {
                form_id: form.form_id.clone(),
            });
        };
        if !field.custom && !field.options.is_empty() {
            return Ok(FormTextOutcome::OptionOnly {
                form_id: form.form_id.clone(),
            });
        }
        let mut consumed_actions = active_form_actions_for_form(&transaction, &form.form_id)?;
        for action in &mut consumed_actions {
            consume_form_action(&transaction, action, now)?;
        }
        form.answers.insert(
            field.key.clone(),
            serde_json::Value::String(text.to_owned()),
        );
        match record_form_answer(
            &transaction,
            form,
            consumed_actions,
            new_action_key,
            new_expires_at,
            now,
        )? {
            RecordedFormAnswer::Advanced {
                form,
                consumed_actions,
                next_action_key,
            } => {
                transaction.commit().map_err(StoreError::Write)?;
                Ok(FormTextOutcome::Advanced {
                    form,
                    consumed_actions,
                    next_action_key,
                })
            }
            RecordedFormAnswer::Submit {
                form,
                consumed_actions,
            } => {
                transaction.commit().map_err(StoreError::Write)?;
                Ok(FormTextOutcome::Submit {
                    form,
                    consumed_actions,
                })
            }
        }
    }

    /// Atomically claims a form for cancellation from a Cancel callback key.
    ///
    /// Validates the action kind, binding, TTL, and form status, consumes the
    /// key and any sibling form actions, clears stored content, and returns
    /// the claimed form so the caller can send one `cancel_form` call. Wrong
    /// kind/user/chat or already-consumed actions return
    /// [`FormCancelOutcome::Unavailable`] without mutation; expired rows
    /// return [`FormCancelOutcome::Expired`] without consumption.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the transaction fails or stored data is
    /// invalid.
    pub fn cancel_pending_form_by_key(
        &self,
        key: &str,
        from_id: u64,
        chat_id: i64,
        now: i64,
    ) -> Result<FormCancelOutcome, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(action) = load_pending_action(&transaction, key)? else {
            return Ok(FormCancelOutcome::Unavailable);
        };
        if action.kind != PENDING_ACTION_KIND_FORM_CHOICE
            || action.from_id != from_id
            || action.chat_id != chat_id
            || action.consumed_at.is_some()
        {
            return Ok(FormCancelOutcome::Unavailable);
        }
        if action.expires_at <= now {
            return Ok(FormCancelOutcome::Expired);
        }
        let Some(form_id) = action.form_id.clone() else {
            return Err(StoreError::InvalidData(
                "form pending action has no form ID",
            ));
        };
        let Some(mut form) = load_pending_form(&transaction, &form_id)? else {
            return Ok(FormCancelOutcome::Unavailable);
        };
        if form.status != FormStatus::Active
            || form.chat_id != chat_id
            || form.from_id != from_id
            || action.session_id.as_deref() != Some(form.session_id.as_str())
        {
            return Ok(FormCancelOutcome::Unavailable);
        }
        if form.expires_at <= now {
            return Ok(FormCancelOutcome::Expired);
        }
        let mut actions = active_form_actions_for_form(&transaction, &form.form_id)?;
        if !actions.iter().any(|candidate| candidate.key == key) {
            return Ok(FormCancelOutcome::Unavailable);
        }
        for action in &mut actions {
            consume_form_action(&transaction, action, now)?;
        }
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET status = 'cancelled',
                     settled_at = ?2,
                     title = '',
                     fields_json = '[]',
                     answers_json = '{}'
                 WHERE form_id = ?1 AND status = 'active'",
                params![form.form_id, now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(FormCancelOutcome::Unavailable);
        }
        scrub_form_in_memory(&mut form, FormStatus::Cancelled, now);
        transaction.commit().map_err(StoreError::Write)?;
        Ok(FormCancelOutcome::Claimed(Box::new(ClaimedForm {
            form,
            actions,
        })))
    }

    /// Atomically claims an active form for cancellation by form ID.
    ///
    /// Used for fail-safe cancellation after delivery failures. Returns `None`
    /// when the form is unknown or no longer active. The form content is
    /// cleared in SQLite and in the returned value; all unconsumed form
    /// actions are consumed and returned for keyboard cleanup.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank form ID, or
    /// [`StoreError`] if the transaction fails or stored data is invalid.
    pub fn claim_pending_form_for_cancel(
        &self,
        form_id: &str,
        now: i64,
    ) -> Result<Option<ClaimedForm>, StoreError> {
        validate_non_blank("form ID must not be empty", form_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut form) = load_pending_form(&transaction, form_id)? else {
            return Ok(None);
        };
        if form.status != FormStatus::Active {
            return Ok(None);
        }
        let mut actions = active_form_actions_for_form(&transaction, form_id)?;
        for action in &mut actions {
            consume_form_action(&transaction, action, now)?;
        }
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET status = 'cancelled',
                     settled_at = ?2,
                     title = '',
                     fields_json = '[]',
                     answers_json = '{}'
                 WHERE form_id = ?1 AND status = 'active'",
                params![form_id, now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        scrub_form_in_memory(&mut form, FormStatus::Cancelled, now);
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(ClaimedForm { form, actions }))
    }

    /// Atomically claims an expired form action and cancels its form.
    ///
    /// Only unconsumed `form_choice` actions with `expires_at <= now` are
    /// claimed; busy-choice and permission actions are never touched. The
    /// action, all sibling form actions for the same form, and the form's
    /// terminal cancellation are updated in one transaction so user
    /// callbacks, expiry tasks, and settlement events cannot double-send.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the transaction fails or stored data is
    /// invalid.
    pub fn claim_expired_form_action(
        &self,
        key: &str,
        now: i64,
    ) -> Result<Option<ClaimedForm>, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(action) = load_pending_action(&transaction, key)? else {
            return Ok(None);
        };
        if action.kind != PENDING_ACTION_KIND_FORM_CHOICE
            || action.consumed_at.is_some()
            || action.expires_at > now
        {
            return Ok(None);
        }
        let Some(form_id) = action.form_id.clone() else {
            return Err(StoreError::InvalidData(
                "form pending action has no form ID",
            ));
        };
        let Some(mut form) = load_pending_form(&transaction, &form_id)? else {
            let mut stale = action;
            consume_form_action(&transaction, &mut stale, now)?;
            transaction.commit().map_err(StoreError::Write)?;
            return Ok(None);
        };
        if form.status != FormStatus::Active {
            let mut stale = action;
            consume_form_action(&transaction, &mut stale, now)?;
            transaction.commit().map_err(StoreError::Write)?;
            return Ok(None);
        }
        let mut actions = active_form_actions_for_form(&transaction, &form_id)?;
        if !actions.iter().any(|candidate| candidate.key == key) {
            return Ok(None);
        }
        for action in &mut actions {
            consume_form_action(&transaction, action, now)?;
        }
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET status = 'cancelled',
                     settled_at = ?2,
                     title = '',
                     fields_json = '[]',
                     answers_json = '{}'
                 WHERE form_id = ?1 AND status = 'active'",
                params![form_id, now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        scrub_form_in_memory(&mut form, FormStatus::Cancelled, now);
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(ClaimedForm { form, actions }))
    }

    /// Atomically claims an expired active form by form ID, independent of
    /// any pending action row. Used by reconciliation and late-text cleanup
    /// when a persisted form has no active action or its action expired.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank form ID, or
    /// [`StoreError`] if the transaction fails or stored data is invalid.
    pub fn claim_expired_form(
        &self,
        form_id: &str,
        now: i64,
    ) -> Result<Option<ClaimedForm>, StoreError> {
        validate_non_blank("form ID must not be empty", form_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut form) = load_pending_form(&transaction, form_id)? else {
            return Ok(None);
        };
        if form.status != FormStatus::Active || form.expires_at > now {
            return Ok(None);
        }
        let mut actions = active_form_actions_for_form(&transaction, form_id)?;
        for action in &mut actions {
            consume_form_action(&transaction, action, now)?;
        }
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET status = 'cancelled',
                     settled_at = ?2,
                     title = '',
                     fields_json = '[]',
                     answers_json = '{}'
                 WHERE form_id = ?1 AND status = 'active' AND expires_at <= ?2",
                params![form_id, now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        scrub_form_in_memory(&mut form, FormStatus::Cancelled, now);
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(ClaimedForm { form, actions }))
    }

    /// Finalizes a submitting or active form after a `reply_form` attempt (or
    /// a local failure). Marks it `settled` on success and `cancelled` on
    /// failure, clears stored content, and consumes any remaining form
    /// actions. Returns `None` when the form is already terminal or unknown.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank form ID, or
    /// [`StoreError`] if the transaction fails or stored data is invalid.
    pub fn finalize_pending_form(
        &self,
        form_id: &str,
        settled: bool,
        now: i64,
    ) -> Result<Option<FormInvalidation>, StoreError> {
        validate_non_blank("form ID must not be empty", form_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut form) = load_pending_form(&transaction, form_id)? else {
            return Ok(None);
        };
        let target = if settled {
            FormStatus::Settled
        } else {
            FormStatus::Cancelled
        };
        if form.status.is_terminal() {
            return Ok(None);
        }
        let mut actions = active_form_actions_for_form(&transaction, form_id)?;
        for action in &mut actions {
            consume_form_action(&transaction, action, now)?;
        }
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET status = ?2,
                     settled_at = ?3,
                     title = '',
                     fields_json = '[]',
                     answers_json = '{}'
                 WHERE form_id = ?1 AND status IN ('active','submitting')",
                params![form_id, target.as_str(), now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        scrub_form_in_memory(&mut form, target, now);
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(FormInvalidation {
            forms: vec![form],
            actions,
        }))
    }

    /// Atomically invalidates a form from `form.replied`/`form.cancelled`
    /// events without any backend call.
    ///
    /// The form must exist, belong to `session_id`, and still be active or
    /// submitting. Duplicate or out-of-band events return `None` without
    /// mutation. Stored content is cleared and all pending form actions are
    /// consumed and returned for keyboard cleanup.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for blank IDs, or [`StoreError`]
    /// if the transaction fails or stored data is invalid.
    pub fn invalidate_pending_form_for_event(
        &self,
        form_id: &str,
        session_id: &str,
        settled: bool,
        now: i64,
    ) -> Result<Option<FormInvalidation>, StoreError> {
        validate_non_blank("form ID must not be empty", form_id)?;
        validate_session_id(session_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let Some(mut form) = load_pending_form(&transaction, form_id)? else {
            return Ok(None);
        };
        if form.session_id != session_id || form.status.is_terminal() {
            return Ok(None);
        }
        let target = if settled {
            FormStatus::Settled
        } else {
            FormStatus::Cancelled
        };
        let mut actions = active_form_actions_for_form(&transaction, form_id)?;
        for action in &mut actions {
            consume_form_action(&transaction, action, now)?;
        }
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET status = ?2,
                     settled_at = ?3,
                     title = '',
                     fields_json = '[]',
                     answers_json = '{}'
                 WHERE form_id = ?1 AND status IN ('active','submitting')",
                params![form_id, target.as_str(), now],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        scrub_form_in_memory(&mut form, target, now);
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(FormInvalidation {
            forms: vec![form],
            actions,
        }))
    }

    /// Atomically invalidates every active/submitting form and every
    /// unconsumed form action in a session (run finalization, `/cancel`
    /// cleanup, or session settlement).
    ///
    /// Busy-choice actions, permission actions, and queued prompts are never
    /// touched. Forms are retained in `cancelled` state with content cleared
    /// for duplicate-event detection.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, or
    /// [`StoreError`] if the transaction fails or stored data is invalid.
    pub fn invalidate_pending_forms_for_session(
        &self,
        session_id: &str,
        now: i64,
    ) -> Result<FormInvalidation, StoreError> {
        validate_session_id(session_id)?;
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let mut forms = {
            let mut statement = transaction
                .prepare(
                    "SELECT form_id, session_id, chat_id, from_id, title, fields_json,
                            current_field, answers_json, status, created_at, expires_at,
                            settled_at, message_id
                     FROM pending_forms
                     WHERE session_id = ?1
                       AND status IN ('active','submitting')
                     ORDER BY created_at ASC, form_id ASC",
                )
                .map_err(StoreError::Read)?;
            let mut rows = statement.query([session_id]).map_err(StoreError::Read)?;
            let mut forms = Vec::new();
            while let Some(row) = rows.next().map_err(StoreError::Read)? {
                forms.push(
                    RawPendingFormRow::from_row(row)
                        .map_err(StoreError::Read)?
                        .into_form()?,
                );
            }
            forms
        };
        if forms.is_empty() {
            let actions = active_form_actions_for_session(&transaction, session_id)?;
            let mut actions = actions;
            for action in &mut actions {
                consume_form_action(&transaction, action, now)?;
            }
            transaction.commit().map_err(StoreError::Write)?;
            return Ok(FormInvalidation {
                forms: Vec::new(),
                actions,
            });
        }
        for form in &mut forms {
            let changed = transaction
                .execute(
                    "UPDATE pending_forms
                     SET status = 'cancelled',
                         settled_at = ?2,
                         title = '',
                         fields_json = '[]',
                         answers_json = '{}'
                     WHERE form_id = ?1 AND status IN ('active','submitting')",
                    params![form.form_id, now],
                )
                .map_err(StoreError::Write)?;
            if changed != 1 {
                return Err(StoreError::InvalidData("form changed concurrently"));
            }
            scrub_form_in_memory(form, FormStatus::Cancelled, now);
        }
        let mut actions = active_form_actions_for_session(&transaction, session_id)?;
        for action in &mut actions {
            consume_form_action(&transaction, action, now)?;
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(FormInvalidation { forms, actions })
    }

    /// Inserts a prompt into the local per-session queue.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a blank session ID, prompt
    /// text, or prompt message ID, or [`StoreError`] if the insert fails.
    pub fn enqueue_prompt(&self, prompt: &NewQueuedPrompt) -> Result<QueuedPrompt, StoreError> {
        validate_session_id(&prompt.session_id)?;
        if !prompt.attachments.is_empty() {
            for attachment in &prompt.attachments {
                if !attachment.is_valid() {
                    return Err(StoreError::InvalidInput("invalid attachment metadata"));
                }
            }
        } else {
            validate_non_blank("prompt text must not be empty", &prompt.prompt_text)?;
        }
        validate_non_blank(
            "prompt message ID must not be empty",
            &prompt.prompt_message_id,
        )?;
        let attachment_json = encode_attachments(&prompt.attachments)?;
        let inserted = self
            .conn
            .execute(
                "INSERT INTO queued_prompts (
                     chat_id,
                     session_id,
                     prompt_text,
                     prompt_message_id,
                     priority,
                     created_at,
                     attachment_json
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    prompt.chat_id,
                    prompt.session_id,
                    prompt.prompt_text,
                    prompt.prompt_message_id,
                    prompt.priority,
                    prompt.created_at,
                    attachment_json,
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
            attachments: prompt.attachments.clone(),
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
                "SELECT id, chat_id, session_id, prompt_text, prompt_message_id, priority, created_at,
                        attachment_json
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
                "SELECT id, chat_id, session_id, prompt_text, prompt_message_id, priority, created_at,
                        attachment_json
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

    /// Persists one outbound message, returning the existing row when its
    /// `dedupe_key` already exists.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for invalid message fields or
    /// [`StoreError::Write`]/[`StoreError::Read`] on database failure.
    pub fn enqueue_outbox(&self, message: &NewOutboxMessage) -> Result<OutboxEnqueue, StoreError> {
        validate_outbox_message(message)?;
        insert_outbox_in_conn(&self.conn, message)
    }

    /// Atomically enqueues multiple outbound messages in order, deduplicating
    /// any existing `dedupe_key` values.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] when any message is invalid, or a
    /// database error if the transaction fails (no rows are inserted).
    pub fn enqueue_outbox_batch(
        &self,
        messages: &[NewOutboxMessage],
    ) -> Result<Vec<OutboxEnqueue>, StoreError> {
        for message in messages {
            validate_outbox_message(message)?;
        }
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let mut results = Vec::with_capacity(messages.len());
        for message in messages {
            results.push(insert_outbox_in_conn(&transaction, message)?);
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(results)
    }

    /// Atomically claims the earliest pending outbox item if it is due.
    ///
    /// Ordering is strict global FIFO by ascending `id`: a later item is never
    /// claimed while an earlier pending item exists, even if that earlier item
    /// is waiting for a retry time. While any row is already `sending`, this
    /// returns `None` so a single worker cannot overlap sends.
    ///
    /// # Errors
    ///
    /// Returns a store error if the transaction or row conversion fails.
    pub fn claim_next_outbox_due(&self, now_ms: i64) -> Result<Option<OutboxItem>, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let sending: Option<i64> = transaction
            .query_row(
                "SELECT id FROM outbox WHERE status = 'sending' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::Read)?;
        if sending.is_some() {
            return Ok(None);
        }
        let raw = transaction
            .query_row(
                "SELECT id, chat_id, kind, payload, fallback_payload, parse_mode,
                        filename, caption, purpose, run_id, dedupe_key, status,
                        attempts, next_attempt_at, created_at, updated_at,
                        sent_message_id, last_error_kind
                 FROM outbox
                 WHERE status = 'pending'
                 ORDER BY id ASC
                 LIMIT 1",
                [],
                RawOutboxRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        let Some(raw) = raw else {
            return Ok(None);
        };
        let item = raw.into_item()?;
        if item.next_attempt_at > now_ms {
            return Ok(None);
        }
        let changed = transaction
            .execute(
                "UPDATE outbox
                 SET status = 'sending', attempts = attempts + 1, updated_at = ?2
                 WHERE id = ?1 AND status = 'pending'",
                params![item.id, now_ms],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        let claimed = load_outbox_item(&transaction, item.id)?
            .ok_or(StoreError::InvalidData("claimed outbox item disappeared"))?;
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(claimed))
    }

    /// Returns the earliest pending item's `next_attempt_at` when no item is
    /// currently sending.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Read`] if the query fails.
    pub fn next_pending_outbox_due_at(&self) -> Result<Option<i64>, StoreError> {
        let sending: Option<i64> = self
            .conn
            .query_row(
                "SELECT id FROM outbox WHERE status = 'sending' LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::Read)?;
        if sending.is_some() {
            return Ok(None);
        }
        self.conn
            .query_row(
                "SELECT next_attempt_at
                 FROM outbox
                 WHERE status = 'pending'
                 ORDER BY id ASC
                 LIMIT 1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(StoreError::Read)
    }

    /// Recovers interrupted sends at startup by returning `sending` rows to
    /// `pending`, due immediately (`next_attempt_at = now_ms`).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Write`] if the update fails.
    pub fn reset_sending_outbox(&self, now_ms: i64) -> Result<usize, StoreError> {
        self.conn
            .execute(
                "UPDATE outbox
                 SET status = 'pending',
                     next_attempt_at = ?1,
                     updated_at = ?1,
                     last_error_kind = 'interrupted'
                 WHERE status = 'sending'",
                [now_ms],
            )
            .map_err(StoreError::Write)
    }

    /// Reschedules a `sending` row for a later retry without clearing content.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an invalid static error kind or
    /// [`StoreError::Write`] on database failure.
    pub fn reschedule_outbox_retry(
        &self,
        id: i64,
        next_attempt_at: i64,
        now_ms: i64,
        error_kind: &str,
    ) -> Result<bool, StoreError> {
        validate_error_kind(error_kind)?;
        let changed = self
            .conn
            .execute(
                "UPDATE outbox
                 SET status = 'pending',
                     next_attempt_at = ?2,
                     updated_at = ?3,
                     last_error_kind = ?4
                 WHERE id = ?1 AND status = 'sending'",
                params![id, next_attempt_at, now_ms, error_kind],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Marks a `sending` row delivered and scrubs its payload/fallback/caption
    /// while retaining minimal metadata.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for a non-positive message ID or
    /// [`StoreError::Write`] on database failure.
    pub fn mark_outbox_done(
        &self,
        id: i64,
        sent_message_id: Option<i64>,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        if sent_message_id.is_some_and(|message_id| message_id <= 0) {
            return Err(StoreError::InvalidInput("sent message ID must be positive"));
        }
        let changed = self
            .conn
            .execute(
                "UPDATE outbox
                 SET status = 'done',
                     sent_message_id = ?2,
                     updated_at = ?3,
                     payload = NULL,
                     fallback_payload = NULL,
                     parse_mode = NULL,
                     filename = NULL,
                     caption = NULL
                 WHERE id = ?1 AND status = 'sending'",
                params![id, sent_message_id, now_ms],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Marks a `sending` row permanently failed and scrubs content.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] for an invalid static error kind or
    /// [`StoreError::Write`] on database failure.
    pub fn mark_outbox_failed(
        &self,
        id: i64,
        error_kind: &str,
        now_ms: i64,
    ) -> Result<bool, StoreError> {
        validate_error_kind(error_kind)?;
        let changed = self
            .conn
            .execute(
                "UPDATE outbox
                 SET status = 'failed',
                     updated_at = ?2,
                     last_error_kind = ?3,
                     payload = NULL,
                     fallback_payload = NULL,
                     parse_mode = NULL,
                     filename = NULL,
                     caption = NULL
                 WHERE id = ?1 AND status = 'sending'",
                params![id, now_ms, error_kind],
            )
            .map_err(StoreError::Write)?;
        Ok(changed == 1)
    }

    /// Replaces a `sending` HTML row with its plain fallback and converts any
    /// later pending HTML rows for the same final-answer run to plain text.
    ///
    /// # Errors
    ///
    /// Returns a store error if the transaction fails.
    pub fn fallback_outbox_html_to_plain(&self, id: i64, now_ms: i64) -> Result<bool, StoreError> {
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let raw = transaction
            .query_row(
                "SELECT id, chat_id, kind, payload, fallback_payload, parse_mode,
                        filename, caption, purpose, run_id, dedupe_key, status,
                        attempts, next_attempt_at, created_at, updated_at,
                        sent_message_id, last_error_kind
                 FROM outbox
                 WHERE id = ?1 AND status = 'sending' AND kind = 'html'",
                [id],
                RawOutboxRow::from_row,
            )
            .optional()
            .map_err(StoreError::Read)?;
        let Some(raw) = raw else {
            return Ok(false);
        };
        let item = raw.into_item()?;
        if item.fallback_payload.is_none() {
            return Ok(false);
        }
        let changed = transaction
            .execute(
                "UPDATE outbox
                 SET kind = 'text',
                     payload = fallback_payload,
                     fallback_payload = NULL,
                     parse_mode = NULL,
                     status = 'pending',
                     next_attempt_at = ?2,
                     updated_at = ?2,
                     last_error_kind = 'html_parse_rejected'
                 WHERE id = ?1 AND status = 'sending' AND kind = 'html'",
                params![id, now_ms],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(false);
        }
        if item.purpose == OutboxPurpose::FinalAnswer
            && let Some(run_id) = item.run_id
        {
            transaction
                .execute(
                    "UPDATE outbox
                     SET kind = 'text',
                         payload = fallback_payload,
                         fallback_payload = NULL,
                         parse_mode = NULL,
                         updated_at = ?2,
                         last_error_kind = 'html_plain_fallback'
                     WHERE run_id = ?1
                       AND purpose = 'final_answer'
                       AND id > ?3
                       AND status = 'pending'
                       AND kind = 'html'
                       AND fallback_payload IS NOT NULL",
                    params![run_id, now_ms, item.id],
                )
                .map_err(StoreError::Write)?;
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(true)
    }

    /// Atomically marks a `sending` document row superseded and inserts its
    /// chunked fallback rows.
    ///
    /// Returns `Ok(None)` when the row is not a `sending` document.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::InvalidInput`] when fallback rows are invalid or
    /// [`StoreError`] if the transaction fails.
    pub fn supersede_outbox_document(
        &self,
        id: i64,
        chunks: &[NewOutboxMessage],
        now_ms: i64,
    ) -> Result<Option<Vec<OutboxEnqueue>>, StoreError> {
        if chunks.is_empty() {
            return Err(StoreError::InvalidInput(
                "document fallback requires at least one chunk",
            ));
        }
        for chunk in chunks {
            validate_outbox_message(chunk)?;
        }
        let transaction = self
            .conn
            .unchecked_transaction()
            .map_err(StoreError::Write)?;
        let changed = transaction
            .execute(
                "UPDATE outbox
                 SET status = 'superseded',
                     updated_at = ?2,
                     last_error_kind = 'document_fallback',
                     payload = NULL,
                     fallback_payload = NULL,
                     parse_mode = NULL,
                     filename = NULL,
                     caption = NULL
                 WHERE id = ?1 AND status = 'sending' AND kind = 'document'",
                params![id, now_ms],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Ok(None);
        }
        let mut results = Vec::with_capacity(chunks.len());
        for chunk in chunks {
            results.push(insert_outbox_in_conn(&transaction, chunk)?);
        }
        transaction.commit().map_err(StoreError::Write)?;
        Ok(Some(results))
    }

    /// Returns one outbox row by ID.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query or row conversion fails.
    pub fn get_outbox_item(&self, id: i64) -> Result<Option<OutboxItem>, StoreError> {
        load_outbox_item(&self.conn, id)
    }

    /// Lists all outbox rows in ascending ID order.
    ///
    /// Intended for tests and diagnostics; payloads are present only for
    /// pending/sending rows.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query or row conversion fails.
    pub fn list_outbox(&self) -> Result<Vec<OutboxItem>, StoreError> {
        let mut statement = self
            .conn
            .prepare(
                "SELECT id, chat_id, kind, payload, fallback_payload, parse_mode,
                        filename, caption, purpose, run_id, dedupe_key, status,
                        attempts, next_attempt_at, created_at, updated_at,
                        sent_message_id, last_error_kind
                 FROM outbox
                 ORDER BY id ASC",
            )
            .map_err(StoreError::Read)?;
        let mut rows = statement.query([]).map_err(StoreError::Read)?;
        let mut items = Vec::new();
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            items.push(
                RawOutboxRow::from_row(row)
                    .map_err(StoreError::Read)?
                    .into_item()?,
            );
        }
        Ok(items)
    }

    /// Returns per-status counts across the whole outbox.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the aggregate query fails.
    pub fn outbox_counts(&self) -> Result<OutboxCounts, StoreError> {
        let mut counts = OutboxCounts::default();
        let mut statement = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM outbox GROUP BY status")
            .map_err(StoreError::Read)?;
        let mut rows = statement.query([]).map_err(StoreError::Read)?;
        while let Some(row) = rows.next().map_err(StoreError::Read)? {
            let status: String = row.get(0).map_err(StoreError::Read)?;
            let count: i64 = row.get(1).map_err(StoreError::Read)?;
            let count = usize::try_from(count)
                .map_err(|_| StoreError::InvalidData("negative outbox count"))?;
            match OutboxStatus::parse(&status)? {
                OutboxStatus::Pending => counts.pending = count,
                OutboxStatus::Sending => counts.sending = count,
                OutboxStatus::Done => counts.done = count,
                OutboxStatus::Failed => counts.failed = count,
                OutboxStatus::Superseded => counts.superseded = count,
            }
        }
        Ok(counts)
    }

    /// Aggregates final-answer outbox rows for a run.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query or count conversion fails.
    pub fn outbox_run_state(&self, run_id: i64) -> Result<OutboxRunState, StoreError> {
        let (pending, sending, done, failed, superseded): (i64, i64, i64, i64, i64) = self
            .conn
            .query_row(
                "SELECT
                     COALESCE(SUM(CASE WHEN status = 'pending' THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN status = 'sending' THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN status = 'done' THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN status = 'failed' THEN 1 ELSE 0 END), 0),
                     COALESCE(SUM(CASE WHEN status = 'superseded' THEN 1 ELSE 0 END), 0)
                 FROM outbox
                 WHERE run_id = ?1 AND purpose = 'final_answer'",
                [run_id],
                |row| {
                    Ok((
                        row.get(0)?,
                        row.get(1)?,
                        row.get(2)?,
                        row.get(3)?,
                        row.get(4)?,
                    ))
                },
            )
            .map_err(StoreError::Read)?;
        let convert = |value: i64| {
            usize::try_from(value).map_err(|_| StoreError::InvalidData("negative outbox count"))
        };
        Ok(OutboxRunState {
            pending: convert(pending)?,
            sending: convert(sending)?,
            done: convert(done)?,
            failed: convert(failed)?,
            superseded: convert(superseded)?,
        })
    }

    /// Counts all pending/sending outbox rows associated with a run (final
    /// answers and terminal run notices).
    ///
    /// # Errors
    ///
    /// Returns [`StoreError`] if the query or count conversion fails.
    pub fn active_outbox_count_for_run(&self, run_id: i64) -> Result<usize, StoreError> {
        let count: i64 = self
            .conn
            .query_row(
                "SELECT COUNT(*) FROM outbox
                 WHERE run_id = ?1 AND status IN ('pending', 'sending')",
                [run_id],
                |row| row.get(0),
            )
            .map_err(StoreError::Read)?;
        usize::try_from(count).map_err(|_| StoreError::InvalidData("negative outbox count"))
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
    attachment_json: Option<String>,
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
            attachment_json: row.get(8)?,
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
        let attachments = decode_attachments(self.attachment_json)?;
        Ok(InboxEntry {
            update_id: self.update_id,
            from_id,
            chat_id: self.chat_id,
            text: self.text,
            message_date: self.message_date,
            status,
            received_at: self.received_at,
            updated_at: self.updated_at,
            attachments,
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

/// Returns true when `kind` is a form pending-action kind.
pub fn is_form_action_kind(kind: &str) -> bool {
    kind == PENDING_ACTION_KIND_FORM_CHOICE
}

const SELECT_PENDING_ACTION_BY_KEY: &str =
    "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
        created_at, expires_at, consumed_at, message_id,
        permission_request_id, permission_action, permission_resources, permission_save,
        form_id, attachment_json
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
    form_id: Option<String>,
    attachment_json: Option<String>,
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
            form_id: row.get(14)?,
            attachment_json: row.get(15)?,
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
        if is_form_action_kind(&self.kind) != self.form_id.is_some() {
            return Err(StoreError::InvalidData(
                "pending form context does not match action kind",
            ));
        }
        if is_form_action_kind(&self.kind) && permission.is_some() {
            return Err(StoreError::InvalidData(
                "form pending action has permission context",
            ));
        }
        let attachments = decode_attachments(self.attachment_json)?;
        if (is_permission_action_kind(&self.kind) || is_form_action_kind(&self.kind))
            && !attachments.is_empty()
        {
            return Err(StoreError::InvalidData(
                "permission or form pending action has attachment metadata",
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
            form_id: self.form_id,
            attachments,
            created_at: self.created_at,
            expires_at: self.expires_at,
            consumed_at: self.consumed_at,
        })
    }
}

enum RecordedFormAnswer {
    Advanced {
        form: PendingForm,
        consumed_actions: Vec<PendingAction>,
        next_action_key: String,
    },
    Submit {
        form: PendingForm,
        consumed_actions: Vec<PendingAction>,
    },
}

fn record_form_answer(
    transaction: &rusqlite::Transaction<'_>,
    mut form: PendingForm,
    consumed_actions: Vec<PendingAction>,
    next_action_key: &str,
    new_expires_at: i64,
    now: i64,
) -> Result<RecordedFormAnswer, StoreError> {
    let is_last = form.current_field + 1 >= form.fields.len();
    if is_last {
        for field in &form.fields {
            if !form.answers.contains_key(&field.key) {
                return Err(StoreError::InvalidData("form answers are incomplete"));
            }
        }
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET status = 'submitting',
                     settled_at = NULL,
                     title = '',
                     fields_json = '[]',
                     answers_json = '{}'
                 WHERE form_id = ?1 AND status = 'active'",
                params![form.form_id],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Err(StoreError::InvalidData("form changed concurrently"));
        }
        form.status = FormStatus::Submitting;
        Ok(RecordedFormAnswer::Submit {
            form,
            consumed_actions,
        })
    } else {
        form.current_field += 1;
        form.expires_at = new_expires_at;
        let answers_json = serde_json::to_string(&form.answers)
            .map_err(|_| StoreError::InvalidInput("invalid form answers"))?;
        let changed = transaction
            .execute(
                "UPDATE pending_forms
                 SET current_field = ?2,
                     answers_json = ?3,
                     expires_at = ?4
                 WHERE form_id = ?1 AND status = 'active'",
                params![
                    form.form_id,
                    form.current_field as i64,
                    answers_json,
                    new_expires_at
                ],
            )
            .map_err(StoreError::Write)?;
        if changed != 1 {
            return Err(StoreError::InvalidData("form changed concurrently"));
        }
        insert_pending_form_action(transaction, &form, next_action_key, now, new_expires_at)?;
        Ok(RecordedFormAnswer::Advanced {
            form,
            consumed_actions,
            next_action_key: next_action_key.to_owned(),
        })
    }
}

fn insert_pending_form_action(
    transaction: &rusqlite::Transaction<'_>,
    form: &PendingForm,
    key: &str,
    created_at: i64,
    expires_at: i64,
) -> Result<(), StoreError> {
    validate_non_blank("form pending action key must not be empty", key)?;
    let from_id = i64::try_from(form.from_id).map_err(|_| StoreError::SenderIdOutOfRange)?;
    let inserted = transaction.execute(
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
             permission_save,
             form_id
         ) VALUES (?1, ?2, ?3, ?4, ?5, '', ?6, ?7, NULL, NULL, NULL, NULL, NULL, NULL, ?8)",
        params![
            key,
            PENDING_ACTION_KIND_FORM_CHOICE,
            form.chat_id,
            from_id,
            form.session_id,
            created_at,
            expires_at,
            form.form_id,
        ],
    );
    match inserted {
        Ok(_) => Ok(()),
        Err(error) if is_unique_violation(&error) => Err(StoreError::PendingActionExists),
        Err(error) => Err(StoreError::Write(error)),
    }
}

const SELECT_PENDING_ACTION_COLUMNS: &str =
    "SELECT key, kind, chat_id, from_id, session_id, prompt_text,
            created_at, expires_at, consumed_at, message_id,
            permission_request_id, permission_action, permission_resources, permission_save,
            form_id, attachment_json
     FROM pending_actions";

fn active_form_actions_for_form(
    transaction: &rusqlite::Transaction<'_>,
    form_id: &str,
) -> Result<Vec<PendingAction>, StoreError> {
    let sql = format!(
        "{SELECT_PENDING_ACTION_COLUMNS}
         WHERE form_id = ?1
           AND kind = 'form_choice'
           AND consumed_at IS NULL
         ORDER BY created_at ASC, key ASC"
    );
    let mut statement = transaction.prepare(&sql).map_err(StoreError::Read)?;
    let mut rows = statement.query([form_id]).map_err(StoreError::Read)?;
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

fn active_form_actions_for_session(
    transaction: &rusqlite::Transaction<'_>,
    session_id: &str,
) -> Result<Vec<PendingAction>, StoreError> {
    let sql = format!(
        "{SELECT_PENDING_ACTION_COLUMNS}
         WHERE session_id = ?1
           AND kind = 'form_choice'
           AND consumed_at IS NULL
         ORDER BY created_at ASC, key ASC"
    );
    let mut statement = transaction.prepare(&sql).map_err(StoreError::Read)?;
    let mut rows = statement.query([session_id]).map_err(StoreError::Read)?;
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

fn consume_form_action(
    transaction: &rusqlite::Transaction<'_>,
    action: &mut PendingAction,
    now: i64,
) -> Result<(), StoreError> {
    let changed = transaction
        .execute(
            "UPDATE pending_actions
             SET consumed_at = ?2
             WHERE key = ?1 AND consumed_at IS NULL AND kind = 'form_choice'",
            params![action.key, now],
        )
        .map_err(StoreError::Write)?;
    if changed != 1 {
        return Err(StoreError::InvalidData("form action changed concurrently"));
    }
    action.consumed_at = Some(now);
    Ok(())
}

fn scrub_form_in_memory(form: &mut PendingForm, status: FormStatus, now: i64) {
    form.title.clear();
    form.fields.clear();
    form.answers.clear();
    form.status = status;
    form.settled_at = Some(now);
}

const SELECT_PENDING_FORM_COLUMNS: &str =
    "SELECT form_id, session_id, chat_id, from_id, title, fields_json,
            current_field, answers_json, status, created_at, expires_at, settled_at,
            message_id
     FROM pending_forms";

fn load_pending_form(
    conn: &rusqlite::Connection,
    form_id: &str,
) -> Result<Option<PendingForm>, StoreError> {
    let sql = format!("{SELECT_PENDING_FORM_COLUMNS} WHERE form_id = ?1");
    let raw = conn
        .query_row(&sql, [form_id], RawPendingFormRow::from_row)
        .optional()
        .map_err(StoreError::Read)?;
    raw.map(RawPendingFormRow::into_form).transpose()
}

struct RawPendingFormRow {
    form_id: String,
    session_id: String,
    chat_id: i64,
    from_id: i64,
    title: String,
    fields_json: String,
    current_field: i64,
    answers_json: String,
    status: String,
    created_at: i64,
    expires_at: i64,
    settled_at: Option<i64>,
    message_id: Option<i64>,
}

impl RawPendingFormRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            form_id: row.get(0)?,
            session_id: row.get(1)?,
            chat_id: row.get(2)?,
            from_id: row.get(3)?,
            title: row.get(4)?,
            fields_json: row.get(5)?,
            current_field: row.get(6)?,
            answers_json: row.get(7)?,
            status: row.get(8)?,
            created_at: row.get(9)?,
            expires_at: row.get(10)?,
            settled_at: row.get(11)?,
            message_id: row.get(12)?,
        })
    }

    fn into_form(self) -> Result<PendingForm, StoreError> {
        let from_id = u64::try_from(self.from_id)
            .map_err(|_| StoreError::InvalidData("negative pending form sender ID"))?;
        let status = FormStatus::parse(&self.status)?;
        let current_field = usize::try_from(self.current_field)
            .map_err(|_| StoreError::InvalidData("invalid pending form field index"))?;
        let fields: Vec<PendingFormField> = serde_json::from_str(&self.fields_json)
            .map_err(|_| StoreError::InvalidData("invalid pending form fields"))?;
        let answers: BTreeMap<String, serde_json::Value> = serde_json::from_str(&self.answers_json)
            .map_err(|_| StoreError::InvalidData("invalid pending form answers"))?;
        if status == FormStatus::Active && !fields.is_empty() && current_field >= fields.len() {
            return Err(StoreError::InvalidData(
                "pending form field index is out of range",
            ));
        }
        Ok(PendingForm {
            form_id: self.form_id,
            session_id: self.session_id,
            chat_id: self.chat_id,
            from_id,
            title: self.title,
            fields,
            current_field,
            answers,
            status,
            created_at: self.created_at,
            expires_at: self.expires_at,
            settled_at: self.settled_at,
            message_id: self.message_id,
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
    attachment_json: Option<String>,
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
            attachment_json: row.get(7)?,
        })
    }

    fn into_prompt(self) -> Result<QueuedPrompt, StoreError> {
        let attachments = decode_attachments(self.attachment_json)?;
        Ok(QueuedPrompt {
            id: self.id,
            chat_id: self.chat_id,
            session_id: self.session_id,
            prompt_text: self.prompt_text,
            prompt_message_id: self.prompt_message_id,
            priority: self.priority,
            created_at: self.created_at,
            attachments,
        })
    }
}

const SELECT_OUTBOX_COLUMNS: &str =
    "SELECT id, chat_id, kind, payload, fallback_payload, parse_mode,
            filename, caption, purpose, run_id, dedupe_key, status,
            attempts, next_attempt_at, created_at, updated_at,
            sent_message_id, last_error_kind
     FROM outbox";

fn load_outbox_item(
    conn: &rusqlite::Connection,
    id: i64,
) -> Result<Option<OutboxItem>, StoreError> {
    let sql = format!("{SELECT_OUTBOX_COLUMNS} WHERE id = ?1");
    let raw = conn
        .query_row(&sql, [id], RawOutboxRow::from_row)
        .optional()
        .map_err(StoreError::Read)?;
    raw.map(RawOutboxRow::into_item).transpose()
}

fn load_outbox_by_dedupe(
    conn: &rusqlite::Connection,
    dedupe_key: &str,
) -> Result<Option<OutboxItem>, StoreError> {
    let sql = format!("{SELECT_OUTBOX_COLUMNS} WHERE dedupe_key = ?1");
    let raw = conn
        .query_row(&sql, [dedupe_key], RawOutboxRow::from_row)
        .optional()
        .map_err(StoreError::Read)?;
    raw.map(RawOutboxRow::into_item).transpose()
}

fn insert_outbox_in_conn(
    conn: &rusqlite::Connection,
    message: &NewOutboxMessage,
) -> Result<OutboxEnqueue, StoreError> {
    let fallback_payload = message.fallback_payload.as_deref();
    let inserted = if message.dedupe_key.is_some() {
        conn.execute(
            "INSERT OR IGNORE INTO outbox (
                 chat_id, kind, payload, fallback_payload, parse_mode, filename,
                 caption, purpose, run_id, dedupe_key, status, attempts,
                 next_attempt_at, created_at, updated_at, sent_message_id,
                 last_error_kind
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10,
                       'pending', 0, ?11, ?11, ?11, NULL, NULL)",
            params![
                message.chat_id,
                message.kind.as_str(),
                message.payload.as_slice(),
                fallback_payload,
                message.parse_mode.as_deref(),
                message.filename.as_deref(),
                message.caption.as_deref(),
                message.purpose.as_str(),
                message.run_id,
                message.dedupe_key.as_deref(),
                message.created_at,
            ],
        )
        .map_err(StoreError::Write)?
    } else {
        conn.execute(
            "INSERT INTO outbox (
                 chat_id, kind, payload, fallback_payload, parse_mode, filename,
                 caption, purpose, run_id, dedupe_key, status, attempts,
                 next_attempt_at, created_at, updated_at, sent_message_id,
                 last_error_kind
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, NULL,
                       'pending', 0, ?10, ?10, ?10, NULL, NULL)",
            params![
                message.chat_id,
                message.kind.as_str(),
                message.payload.as_slice(),
                fallback_payload,
                message.parse_mode.as_deref(),
                message.filename.as_deref(),
                message.caption.as_deref(),
                message.purpose.as_str(),
                message.run_id,
                message.created_at,
            ],
        )
        .map_err(StoreError::Write)?
    };

    if inserted == 1 {
        let item = load_outbox_item(conn, conn.last_insert_rowid())?
            .ok_or(StoreError::InvalidData("inserted outbox item disappeared"))?;
        return Ok(OutboxEnqueue {
            item,
            inserted: true,
        });
    }

    if let Some(dedupe_key) = message.dedupe_key.as_deref()
        && let Some(item) = load_outbox_by_dedupe(conn, dedupe_key)?
    {
        return Ok(OutboxEnqueue {
            item,
            inserted: false,
        });
    }
    Err(StoreError::Write(rusqlite::Error::QueryReturnedNoRows))
}

struct RawOutboxRow {
    id: i64,
    chat_id: i64,
    kind: String,
    payload: Option<Vec<u8>>,
    fallback_payload: Option<Vec<u8>>,
    parse_mode: Option<String>,
    filename: Option<String>,
    caption: Option<String>,
    purpose: String,
    run_id: Option<i64>,
    dedupe_key: Option<String>,
    status: String,
    attempts: i64,
    next_attempt_at: i64,
    created_at: i64,
    updated_at: i64,
    sent_message_id: Option<i64>,
    last_error_kind: Option<String>,
}

impl RawOutboxRow {
    fn from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            chat_id: row.get(1)?,
            kind: row.get(2)?,
            payload: row.get(3)?,
            fallback_payload: row.get(4)?,
            parse_mode: row.get(5)?,
            filename: row.get(6)?,
            caption: row.get(7)?,
            purpose: row.get(8)?,
            run_id: row.get(9)?,
            dedupe_key: row.get(10)?,
            status: row.get(11)?,
            attempts: row.get(12)?,
            next_attempt_at: row.get(13)?,
            created_at: row.get(14)?,
            updated_at: row.get(15)?,
            sent_message_id: row.get(16)?,
            last_error_kind: row.get(17)?,
        })
    }

    fn into_item(self) -> Result<OutboxItem, StoreError> {
        let kind = OutboxKind::parse(&self.kind)?;
        let purpose = OutboxPurpose::parse(&self.purpose)?;
        let status = OutboxStatus::parse(&self.status)?;
        let attempts = u32::try_from(self.attempts)
            .map_err(|_| StoreError::InvalidData("invalid outbox attempts"))?;
        if self.chat_id <= 0 {
            return Err(StoreError::InvalidData("non-positive outbox chat ID"));
        }
        if status.is_terminal() {
            if self.payload.is_some() || self.fallback_payload.is_some() {
                return Err(StoreError::InvalidData(
                    "terminal outbox item still has content",
                ));
            }
        } else if self.payload.as_ref().is_none_or(Vec::is_empty) {
            return Err(StoreError::InvalidData(
                "pending outbox item has no payload",
            ));
        }
        Ok(OutboxItem {
            id: self.id,
            chat_id: self.chat_id,
            kind,
            payload: self.payload,
            fallback_payload: self.fallback_payload,
            parse_mode: self.parse_mode,
            filename: self.filename,
            caption: self.caption,
            purpose,
            run_id: self.run_id,
            dedupe_key: self.dedupe_key,
            status,
            attempts,
            next_attempt_at: self.next_attempt_at,
            created_at: self.created_at,
            updated_at: self.updated_at,
            sent_message_id: self.sent_message_id,
            last_error_kind: self.last_error_kind,
        })
    }
}

fn session_alias_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SessionAlias> {
    Ok(SessionAlias {
        id: row.get(0)?,
        chat_id: row.get(1)?,
        project_name: row.get(2)?,
        session_id: row.get(3)?,
        alias: row.get(4)?,
        created_at: row.get(5)?,
    })
}

fn quote_sqlite_identifier(name: &str) -> String {
    let mut quoted = String::with_capacity(name.len() + 2);
    quoted.push('"');
    for character in name.chars() {
        if character == '"' {
            quoted.push('"');
        }
        quoted.push(character);
    }
    quoted.push('"');
    quoted
}

fn read_table_snapshot(conn: &Connection) -> rusqlite::Result<BTreeMap<String, i64>> {
    let names: Vec<String> = {
        let mut statement = conn.prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
             ORDER BY name",
        )?;
        let rows = statement.query_map([], |row| row.get(0))?;
        rows.collect::<rusqlite::Result<Vec<String>>>()?
    };
    let mut counts = BTreeMap::new();
    for name in names {
        let sql = format!("SELECT COUNT(*) FROM {}", quote_sqlite_identifier(&name));
        let count: i64 = conn.query_row(&sql, [], |row| row.get(0))?;
        counts.insert(name, count);
    }
    Ok(counts)
}

fn pragma_check_is_ok(conn: &Connection, pragma: &str) -> rusqlite::Result<bool> {
    let sql = match pragma {
        "quick_check" => "PRAGMA quick_check",
        "integrity_check" => "PRAGMA integrity_check",
        _ => return Ok(false),
    };
    let mut statement = conn.prepare(sql)?;
    let mut rows = statement.query([])?;
    let Some(row) = rows.next()? else {
        return Ok(false);
    };
    let result: String = row.get(0)?;
    if result != "ok" {
        return Ok(false);
    }
    Ok(rows.next()?.is_none())
}

fn verify_pre_v10_backup(
    backup_path: &Path,
    expected_version: i64,
    expected_snapshot: &BTreeMap<String, i64>,
) -> Result<(), StoreError> {
    let conn = Connection::open_with_flags(
        backup_path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| StoreError::MigrationBackup("failed to open pre-v10 backup read-only"))?;
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .map_err(|_| StoreError::MigrationBackup("failed to read pre-v10 backup schema"))?;
    if version != expected_version {
        return Err(StoreError::MigrationBackup(
            "pre-v10 backup schema version mismatch",
        ));
    }
    if !pragma_check_is_ok(&conn, "quick_check").unwrap_or(false) {
        return Err(StoreError::MigrationBackup(
            "pre-v10 backup quick_check failed",
        ));
    }
    if !pragma_check_is_ok(&conn, "integrity_check").unwrap_or(false) {
        return Err(StoreError::MigrationBackup(
            "pre-v10 backup integrity_check failed",
        ));
    }
    let snapshot = read_table_snapshot(&conn)
        .map_err(|_| StoreError::MigrationBackup("failed to inspect pre-v10 backup tables"))?;
    if &snapshot != expected_snapshot {
        return Err(StoreError::MigrationBackup(
            "pre-v10 backup row counts mismatch",
        ));
    }
    Ok(())
}

fn create_private_file(path: &Path) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.create_new(true).read(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    drop(file);
    Ok(())
}

fn set_private_permissions(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        Ok(())
    }
}

fn prepare_pre_v10_backup(
    db_path: &Path,
    live: &Connection,
    version: i64,
    snapshot: &BTreeMap<String, i64>,
) -> Result<(), StoreError> {
    let backup_path = pre_v10_backup_path(db_path);
    match fs::symlink_metadata(&backup_path) {
        Ok(metadata) => {
            if !metadata.file_type().is_file() {
                return Err(StoreError::MigrationBackup(
                    "pre-v10 backup path is not a regular file",
                ));
            }
            set_private_permissions(&backup_path).map_err(|_| {
                StoreError::MigrationBackup("failed to restrict pre-v10 backup permissions")
            })?;
            return verify_pre_v10_backup(&backup_path, version, snapshot);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(_) => {
            return Err(StoreError::MigrationBackup(
                "failed to inspect pre-v10 backup path",
            ));
        }
    }

    let unique = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    let mut temp_name = backup_path.as_os_str().to_os_string();
    temp_name.push(format!(".tmp-{}-{unique}", std::process::id()));
    let temp_path = PathBuf::from(temp_name);

    let result = (|| -> Result<(), StoreError> {
        create_private_file(&temp_path)
            .map_err(|_| StoreError::MigrationBackup("failed to create pre-v10 backup"))?;
        {
            let mut destination = Connection::open_with_flags(
                &temp_path,
                OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
            )
            .map_err(|_| StoreError::MigrationBackup("failed to open pre-v10 backup"))?;
            let backup = Backup::new(live, &mut destination)
                .map_err(|_| StoreError::MigrationBackup("failed to start pre-v10 backup"))?;
            backup
                .run_to_completion(100, Duration::from_millis(1), None)
                .map_err(|_| StoreError::MigrationBackup("failed to copy pre-v10 backup"))?;
        }
        set_private_permissions(&temp_path).map_err(|_| {
            StoreError::MigrationBackup("failed to restrict pre-v10 backup permissions")
        })?;
        verify_pre_v10_backup(&temp_path, version, snapshot)
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temp_path);
        return Err(error);
    }
    if fs::rename(&temp_path, &backup_path).is_err() {
        let _ = fs::remove_file(&temp_path);
        return Err(StoreError::MigrationBackup(
            "failed to finalize pre-v10 backup",
        ));
    }
    set_private_permissions(&backup_path).map_err(|_| {
        StoreError::MigrationBackup("failed to restrict pre-v10 backup permissions")
    })?;
    Ok(())
}

fn verify_migration_post_checks(
    conn: &Connection,
    pre_snapshot: &BTreeMap<String, i64>,
) -> Result<(), StoreError> {
    if !pragma_check_is_ok(conn, "quick_check").unwrap_or(false) {
        return Err(StoreError::MigrationVerification(
            "post-migration quick_check failed",
        ));
    }
    if !pragma_check_is_ok(conn, "integrity_check").unwrap_or(false) {
        return Err(StoreError::MigrationVerification(
            "post-migration integrity_check failed",
        ));
    }
    let post_snapshot = read_table_snapshot(conn)
        .map_err(|_| StoreError::MigrationVerification("post-migration table inspection failed"))?;
    for (table, count) in pre_snapshot {
        if post_snapshot.get(table) != Some(count) {
            return Err(StoreError::MigrationVerification(
                "post-migration row counts changed",
            ));
        }
    }
    for table in ["chat_settings", "session_aliases", "bridge_cursors"] {
        if !post_snapshot.contains_key(table) {
            return Err(StoreError::MigrationVerification(
                "post-migration schema incomplete",
            ));
        }
    }
    for table in ["inbox", "pending_actions", "queued_prompts"] {
        let sql = format!("SELECT attachment_json FROM {table} WHERE attachment_json IS NOT NULL");
        let mut statement = conn.prepare(&sql).map_err(|_| {
            StoreError::MigrationVerification("post-migration attachment metadata unavailable")
        })?;
        let mut rows = statement.query([]).map_err(|_| {
            StoreError::MigrationVerification("post-migration attachment metadata unreadable")
        })?;
        while let Some(row) = rows.next().map_err(|_| {
            StoreError::MigrationVerification("post-migration attachment metadata unreadable")
        })? {
            let raw: Option<String> = row.get(0).map_err(|_| {
                StoreError::MigrationVerification("post-migration attachment metadata unreadable")
            })?;
            decode_attachments(raw).map_err(|_| {
                StoreError::MigrationVerification(
                    "post-migration attachment metadata failed validation",
                )
            })?;
        }
    }
    Ok(())
}

fn validate_outbox_message(message: &NewOutboxMessage) -> Result<(), StoreError> {
    if message.chat_id <= 0 {
        return Err(StoreError::InvalidInput("outbox chat ID must be positive"));
    }
    if message.created_at < 0 {
        return Err(StoreError::InvalidInput(
            "outbox timestamp must not be negative",
        ));
    }
    if message.payload.is_empty() {
        return Err(StoreError::InvalidInput("outbox payload must not be empty"));
    }
    if message.payload.len() > MAX_OUTBOX_PAYLOAD_BYTES {
        return Err(StoreError::InvalidInput("outbox payload is too large"));
    }
    if let Some(fallback) = &message.fallback_payload {
        if fallback.is_empty() {
            return Err(StoreError::InvalidInput(
                "outbox fallback payload must not be empty",
            ));
        }
        if fallback.len() > MAX_OUTBOX_PAYLOAD_BYTES {
            return Err(StoreError::InvalidInput(
                "outbox fallback payload is too large",
            ));
        }
    }

    match message.kind {
        OutboxKind::Text => {
            if message.parse_mode.is_some()
                || message.filename.is_some()
                || message.caption.is_some()
                || message.fallback_payload.is_some()
            {
                return Err(StoreError::InvalidInput(
                    "text outbox item has incompatible metadata",
                ));
            }
            std::str::from_utf8(&message.payload)
                .map_err(|_| StoreError::InvalidInput("text outbox payload is not UTF-8"))?;
        }
        OutboxKind::Html => {
            if message.filename.is_some() || message.caption.is_some() {
                return Err(StoreError::InvalidInput(
                    "HTML outbox item has incompatible metadata",
                ));
            }
            validate_outbox_parse_mode(message.parse_mode.as_deref(), true)?;
            std::str::from_utf8(&message.payload)
                .map_err(|_| StoreError::InvalidInput("HTML outbox payload is not UTF-8"))?;
            let fallback = message
                .fallback_payload
                .as_ref()
                .ok_or(StoreError::InvalidInput(
                    "HTML outbox item requires a plain fallback",
                ))?;
            std::str::from_utf8(fallback).map_err(|_| {
                StoreError::InvalidInput("HTML outbox fallback payload is not UTF-8")
            })?;
        }
        OutboxKind::Document => {
            validate_outbox_parse_mode(message.parse_mode.as_deref(), false)?;
            let filename = message.filename.as_deref().ok_or(StoreError::InvalidInput(
                "document outbox item requires a filename",
            ))?;
            validate_outbox_filename(filename)?;
            if message
                .caption
                .as_deref()
                .is_some_and(|caption| caption.chars().count() > 1024)
            {
                return Err(StoreError::InvalidInput(
                    "document outbox caption is too long",
                ));
            }
            if let Some(fallback) = &message.fallback_payload {
                std::str::from_utf8(fallback).map_err(|_| {
                    StoreError::InvalidInput("document fallback payload is not UTF-8")
                })?;
            }
        }
    }

    if let Some(dedupe_key) = message.dedupe_key.as_deref()
        && (dedupe_key.is_empty()
            || dedupe_key.len() > 256
            || dedupe_key
                .chars()
                .any(|character| character.is_whitespace() || character.is_control()))
    {
        return Err(StoreError::InvalidInput(
            "outbox dedupe key must be a bounded non-whitespace token",
        ));
    }

    match message.purpose {
        OutboxPurpose::Notification => {
            if message.run_id.is_some() {
                return Err(StoreError::InvalidInput(
                    "notification outbox item must not reference a run",
                ));
            }
        }
        OutboxPurpose::FinalAnswer => {
            if !message.run_id.is_some_and(|run_id| run_id > 0) {
                return Err(StoreError::InvalidInput(
                    "final answer outbox item requires a positive run ID",
                ));
            }
            if message.dedupe_key.is_none() {
                return Err(StoreError::InvalidInput(
                    "final answer outbox item requires a dedupe key",
                ));
            }
        }
        OutboxPurpose::RunNotice => {
            if !message.run_id.is_some_and(|run_id| run_id > 0) {
                return Err(StoreError::InvalidInput(
                    "run notice outbox item requires a positive run ID",
                ));
            }
        }
    }
    Ok(())
}

fn validate_outbox_parse_mode(parse_mode: Option<&str>, required: bool) -> Result<(), StoreError> {
    let Some(parse_mode) = parse_mode else {
        if required {
            return Err(StoreError::InvalidInput(
                "HTML outbox item requires parse_mode",
            ));
        }
        return Ok(());
    };
    if parse_mode.trim().is_empty()
        || parse_mode.len() > 32
        || parse_mode.chars().any(char::is_control)
    {
        return Err(StoreError::InvalidInput("invalid outbox parse mode"));
    }
    Ok(())
}

fn validate_outbox_filename(filename: &str) -> Result<(), StoreError> {
    if filename.trim().is_empty()
        || filename.len() > 255
        || filename.trim() != filename
        || filename == "."
        || filename == ".."
        || filename.contains('/')
        || filename.contains('\\')
        || filename.chars().any(char::is_control)
    {
        return Err(StoreError::InvalidInput("invalid outbox document filename"));
    }
    Ok(())
}

fn validate_error_kind(error_kind: &str) -> Result<(), StoreError> {
    if error_kind.is_empty()
        || error_kind.len() > 64
        || !error_kind.chars().all(|character| {
            character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
        })
    {
        return Err(StoreError::InvalidInput("invalid outbox error kind"));
    }
    Ok(())
}

fn validate_project_name(project_name: &str) -> Result<(), StoreError> {
    if project_name.trim().is_empty() {
        return Err(StoreError::InvalidInput("project name must not be empty"));
    }
    if project_name.chars().count() > 64 {
        return Err(StoreError::InvalidInput("project name is too long"));
    }
    if project_name
        .chars()
        .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(StoreError::InvalidInput(
            "project name must not contain whitespace or control characters",
        ));
    }
    Ok(())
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

fn validate_chat_id(chat_id: i64) -> Result<(), StoreError> {
    if chat_id <= 0 {
        Err(StoreError::InvalidInput("chat ID must be positive"))
    } else {
        Ok(())
    }
}

fn is_valid_alias_string(alias: &str) -> bool {
    let bytes = alias.as_bytes();
    (1..=MAX_ALIAS_BYTES).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes[1..].iter().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_' || *byte == b'-'
        })
}

fn validate_alias(alias: &str) -> Result<(), StoreError> {
    if is_valid_alias_string(alias) {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(
            "alias must match [a-z0-9][a-z0-9_-]{0,31}",
        ))
    }
}

fn validate_alias_project_name(project_name: &str) -> Result<(), StoreError> {
    if is_valid_project_name_arg(project_name) {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(
            "project name must be a safe trusted config key",
        ))
    }
}

fn validate_alias_session_id(session_id: &str) -> Result<(), StoreError> {
    if is_valid_session_id(session_id) {
        Ok(())
    } else {
        Err(StoreError::InvalidInput("session ID is invalid"))
    }
}

fn is_valid_cursor_message_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_CURSOR_MESSAGE_ID_BYTES
        && !value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

fn validate_cursor_message_id(value: &str) -> Result<(), StoreError> {
    if is_valid_cursor_message_id(value) {
        Ok(())
    } else {
        Err(StoreError::InvalidInput(
            "bridge cursor message ID must be 1-255 non-whitespace characters",
        ))
    }
}

fn validate_cursor_last_created(last_created: Option<i64>) -> Result<(), StoreError> {
    if last_created.is_some_and(|value| value < 0) {
        Err(StoreError::InvalidInput(
            "bridge cursor timestamp must not be negative",
        ))
    } else {
        Ok(())
    }
}

fn validate_stored_alias(alias: &SessionAlias) -> Result<(), StoreError> {
    if alias.chat_id <= 0
        || alias.created_at < 0
        || !is_valid_project_name_arg(&alias.project_name)
        || !is_valid_session_id(&alias.session_id)
        || !is_valid_alias_string(&alias.alias)
    {
        Err(StoreError::InvalidData("invalid stored session alias"))
    } else {
        Ok(())
    }
}

fn validate_stored_cursor(cursor: &BridgeCursor) -> Result<(), StoreError> {
    if cursor.chat_id <= 0
        || cursor.updated_at < 0
        || !is_valid_session_id(&cursor.session_id)
        || cursor
            .last_message_id
            .as_deref()
            .is_some_and(|value| !is_valid_cursor_message_id(value))
        || cursor.last_created.is_some_and(|value| value < 0)
    {
        Err(StoreError::InvalidData("invalid stored bridge cursor"))
    } else {
        Ok(())
    }
}

fn validate_runtime_state_key(key: &str) -> Result<(), StoreError> {
    if key.is_empty()
        || key.len() > 64
        || !key
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
    {
        return Err(StoreError::InvalidInput(
            "runtime state key must be 1-64 lowercase ASCII letters, digits, or underscores",
        ));
    }
    Ok(())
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
