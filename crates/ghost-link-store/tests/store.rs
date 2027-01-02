use std::fs;

use ghost_link_core::{
    Admission, ChatKind, ImageAttachment, ImageMime, MAX_ALBUM_IMAGES, MAX_PDF_ATTACHMENT_BYTES,
    MAX_PDF_REPORTED_FILE_SIZE, MAX_VOICE_ATTACHMENT_BYTES, MAX_VOICE_REPORTED_FILE_SIZE,
    MediaAttachment, MessageAttachment, MessageUpdate, PDF_MIME, PdfAttachment, RunStatus,
    VOICE_MIME, VoiceAttachment, admit_update,
};
use ghost_link_store::{
    FormCancelOutcome, FormOptionOutcome, FormStatus, FormTextOutcome, InboxEntry, InboxStatus,
    NewInboxEntry, NewPendingAction, NewPendingForm, NewQueuedPrompt,
    PENDING_ACTION_KIND_BUSY_CHOICE, PENDING_ACTION_KIND_FORM_CHOICE,
    PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM, PENDING_ACTION_KIND_PERMISSION_CHOICE,
    PENDING_ACTION_KIND_STALE_MESSAGE, PendingFormField, PendingFormOption, PendingPermission,
    QueuedPrompt, RUNTIME_STATE_LAST_POLL_AT, RunRecord, SCHEMA_VERSION, Store, StoreError,
    TakePendingAction, is_form_action_kind, is_permission_action_kind,
};
use rusqlite::{Connection, OptionalExtension, params};
use tempfile::tempdir;

const ALLOWED_ID: u64 = 123_456_789;
const CHAT_ID: i64 = 123_456_789;
const MESSAGE_DATE: i64 = 1_767_000_000;
const RECEIVED_AT: i64 = 1_767_000_100;

const V1_SCHEMA: &str = r"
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

fn accepted_update(update_id: i64, text: Option<&str>) -> ghost_link_core::AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(ALLOWED_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date: MESSAGE_DATE,
        attachment: None,
    };
    match admit_update(&update, &[ALLOWED_ID]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("test update must be accepted: {reason}"),
    }
}

fn entry(update_id: i64, text: Option<&str>, received_at: i64) -> NewInboxEntry {
    let accepted = accepted_update(update_id, text);
    NewInboxEntry::from_accepted(&accepted, received_at)
}

#[test]
fn in_memory_migration_creates_schema_and_user_version() {
    let store = Store::open_in_memory().expect("open in-memory store");
    assert!(store.list_all().expect("list empty inbox").is_empty());

    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let store = Store::open(&path).expect("open file store");
        assert!(
            store
                .insert_received(&entry(10, Some("/start"), RECEIVED_AT))
                .expect("insert")
        );
    }

    let conn = Connection::open(&path).expect("open raw connection");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 10);

    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
             ORDER BY name",
        )
        .expect("prepare table list");
    let tables: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .expect("query table list")
        .collect::<Result<_, _>>()
        .expect("collect table names");
    assert_eq!(
        tables,
        [
            "bridge_cursors",
            "chat_settings",
            "chat_state",
            "inbox",
            "outbox",
            "pending_actions",
            "pending_forms",
            "queued_prompts",
            "runs",
            "runtime_state",
            "session_aliases"
        ]
    );

    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(inbox)")
        .expect("prepare table_info")
        .query_map([], |row| row.get::<_, String>(1))
        .expect("query table_info")
        .collect::<Result<_, _>>()
        .expect("collect column names");
    assert_eq!(
        columns,
        [
            "update_id",
            "from_id",
            "chat_id",
            "message_text",
            "message_date",
            "status",
            "received_at",
            "updated_at",
            "attachment_json",
        ]
    );

    let pending_columns: Vec<String> = conn
        .prepare("PRAGMA table_info(pending_actions)")
        .expect("prepare pending table_info")
        .query_map([], |row| row.get::<_, String>(1))
        .expect("query pending table_info")
        .collect::<Result<_, _>>()
        .expect("collect pending column names");
    assert_eq!(
        pending_columns,
        [
            "key",
            "kind",
            "chat_id",
            "from_id",
            "session_id",
            "prompt_text",
            "created_at",
            "expires_at",
            "consumed_at",
            "message_id",
            "permission_request_id",
            "permission_action",
            "permission_resources",
            "permission_save",
            "form_id",
            "attachment_json",
        ]
    );

    let status_error = conn
        .execute("UPDATE inbox SET status = 'bogus' WHERE update_id = 10", [])
        .expect_err("status CHECK constraint must reject unknown statuses");
    assert!(
        status_error.to_string().contains("CHECK constraint failed"),
        "{status_error}"
    );
}

#[test]
fn from_accepted_maps_all_fields_and_preserves_optional_text() {
    let accepted = accepted_update(77, Some("/help"));
    let new_entry = NewInboxEntry::from_accepted(&accepted, RECEIVED_AT);
    assert_eq!(new_entry.update_id, 77);
    assert_eq!(new_entry.from_id, ALLOWED_ID);
    assert_eq!(new_entry.chat_id, CHAT_ID);
    assert_eq!(new_entry.text.as_deref(), Some("/help"));
    assert_eq!(new_entry.message_date, MESSAGE_DATE);
    assert_eq!(new_entry.received_at, RECEIVED_AT);

    let store = Store::open_in_memory().expect("open in-memory store");
    assert!(
        store
            .insert_received(&new_entry)
            .expect("insert text entry")
    );
    assert!(
        store
            .insert_received(&entry(78, None, RECEIVED_AT))
            .expect("insert text-less entry")
    );

    let with_text = store.get(77).expect("get").expect("row exists");
    assert_eq!(with_text.text.as_deref(), Some("/help"));
    assert_eq!(with_text.status, InboxStatus::Received);
    assert_eq!(with_text.received_at, RECEIVED_AT);
    assert_eq!(with_text.updated_at, RECEIVED_AT);

    let without_text = store.get(78).expect("get").expect("row exists");
    assert_eq!(without_text.text, None);
    assert_eq!(without_text.from_id, ALLOWED_ID);
}

#[test]
fn insert_new_returns_true_and_duplicate_returns_false_without_modifying_row() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let store = Store::open(&path).expect("open store");

    let original = entry(100, Some("original text"), RECEIVED_AT);
    assert!(store.insert_received(&original).expect("first insert"));
    assert!(store.mark_dispatching(100).expect("mark dispatching"));
    let before = store.get(100).expect("get").expect("row exists");
    assert_eq!(before.status, InboxStatus::Dispatching);

    let duplicate = NewInboxEntry {
        update_id: 100,
        from_id: 555_555_555,
        chat_id: -999,
        text: Some("replacement text".to_owned()),
        message_date: MESSAGE_DATE + 99,
        received_at: RECEIVED_AT + 999,
        attachments: Vec::new(),
    };
    assert!(!store.insert_received(&duplicate).expect("duplicate insert"));

    let after = store.get(100).expect("get").expect("row exists");
    assert_eq!(after, before);
    assert_eq!(after.status, InboxStatus::Dispatching);
    assert_eq!(after.from_id, ALLOWED_ID);
    assert_eq!(after.chat_id, CHAT_ID);
    assert_eq!(after.text.as_deref(), Some("original text"));
    assert_eq!(after.received_at, RECEIVED_AT);
    assert_eq!(after.updated_at, before.updated_at);
}

#[test]
fn status_transitions_only_follow_received_dispatching_done() {
    let store = Store::open_in_memory().expect("open in-memory store");

    assert!(!store.mark_dispatching(999).expect("missing row"));
    assert!(!store.mark_done(999).expect("missing row"));

    assert!(
        store
            .insert_received(&entry(1, Some("/start"), RECEIVED_AT))
            .expect("insert")
    );
    assert!(
        !store
            .mark_done(1)
            .expect("done from received must be rejected")
    );
    assert_eq!(
        store.get(1).expect("get").unwrap().status,
        InboxStatus::Received
    );

    assert!(store.mark_dispatching(1).expect("received -> dispatching"));
    assert!(
        !store
            .mark_dispatching(1)
            .expect("dispatching -> dispatching must be rejected")
    );
    assert_eq!(
        store.get(1).expect("get").unwrap().status,
        InboxStatus::Dispatching
    );

    assert!(store.mark_done(1).expect("dispatching -> done"));
    assert_eq!(
        store.get(1).expect("get").unwrap().status,
        InboxStatus::Done
    );
    assert!(!store.mark_done(1).expect("done -> done must be rejected"));
    assert!(
        !store
            .mark_dispatching(1)
            .expect("done -> dispatching must be rejected")
    );
    assert_eq!(
        store.get(1).expect("get").unwrap().status,
        InboxStatus::Done
    );
}

#[test]
fn list_all_orders_by_update_id_and_get_returns_none_for_missing() {
    let store = Store::open_in_memory().expect("open in-memory store");
    for update_id in [30, 10, 20] {
        assert!(
            store
                .insert_received(&entry(update_id, Some("/status"), RECEIVED_AT))
                .expect("insert")
        );
    }

    let ids: Vec<i64> = store
        .list_all()
        .expect("list_all")
        .into_iter()
        .map(|row| row.update_id)
        .collect();
    assert_eq!(ids, [10, 20, 30]);
    assert!(store.get(40).expect("get missing").is_none());
}

#[cfg(unix)]
#[test]
fn database_file_is_restricted_to_0600_on_unix() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let store = Store::open(&path).expect("open new store");
    let mode = fs::metadata(&path).expect("stat db").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    drop(store);

    fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).expect("loosen permissions");
    let store = Store::open(&path).expect("reopen store");
    let mode = fs::metadata(&path).expect("stat db").permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    drop(store);
}

#[test]
fn reopened_database_persists_rows_and_statuses() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");

    let expected = {
        let store = Store::open(&path).expect("open store");
        assert!(
            store
                .insert_received(&entry(1, Some("/start"), RECEIVED_AT))
                .expect("insert 1")
        );
        assert!(
            store
                .insert_received(&entry(2, None, RECEIVED_AT + 1))
                .expect("insert 2")
        );
        assert!(store.mark_dispatching(1).expect("mark dispatching"));
        assert!(store.mark_done(1).expect("mark done"));
        assert!(store.mark_dispatching(2).expect("mark dispatching 2"));
        store.list_all().expect("list before reopen")
    };

    let store = Store::open(&path).expect("reopen store");
    let actual = store.list_all().expect("list after reopen");
    assert_eq!(actual, expected);
    assert_eq!(actual[0].status, InboxStatus::Done);
    assert_eq!(actual[1].status, InboxStatus::Dispatching);
    assert_eq!(actual[0].text.as_deref(), Some("/start"));
    assert_eq!(actual[1].text, None);
}

#[test]
fn newer_database_schema_version_is_rejected() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let conn = Connection::open(&path).expect("create raw database");
        conn.pragma_update(None, "user_version", 999_i64)
            .expect("set newer user_version");
    }

    let error = match Store::open(&path) {
        Ok(_) => panic!("newer schema must be rejected"),
        Err(error) => error,
    };
    assert!(
        matches!(
            error,
            StoreError::UnsupportedSchema {
                found: 999,
                supported: SCHEMA_VERSION
            }
        ),
        "unexpected error: {error:?}"
    );
    assert!(error.to_string().contains("999"), "{error}");
    assert!(
        error
            .to_string()
            .contains(&format!("supported version {SCHEMA_VERSION}")),
        "{error}"
    );

    let conn = Connection::open(&path).expect("open raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, 999);
}

#[test]
fn debug_output_redacts_message_text_for_entries() {
    const SECRET_TEXT: &str = "private prompt content /start";
    let new_entry = entry(5, Some(SECRET_TEXT), RECEIVED_AT);
    let rendered = format!("{new_entry:?}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
    assert!(!rendered.contains(SECRET_TEXT), "{rendered}");
    assert!(!rendered.contains("private prompt"), "{rendered}");

    let store = Store::open_in_memory().expect("open in-memory store");
    assert!(store.insert_received(&new_entry).expect("insert"));
    let stored: InboxEntry = store.get(5).expect("get").expect("row exists");
    let rendered = format!("{stored:?}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
    assert!(!rendered.contains(SECRET_TEXT), "{rendered}");
}

#[test]
fn migrates_v1_database_in_place_preserving_inbox_rows() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let conn = Connection::open(&path).expect("create v1 database");
        conn.execute_batch(V1_SCHEMA).expect("apply v1 schema");
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status, received_at,
                 updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, 'dispatching', ?6, ?7)",
            params![
                501_i64,
                i64::try_from(ALLOWED_ID).expect("allowed ID fits"),
                CHAT_ID,
                "/status",
                MESSAGE_DATE,
                RECEIVED_AT,
                RECEIVED_AT + 5,
            ],
        )
        .expect("insert v1 inbox row");
        conn.pragma_update(None, "user_version", 1_i64)
            .expect("set v1 user_version");
    }

    let store = Store::open(&path).expect("migrate v1 to v3");
    let rows = store.list_all().expect("list preserved inbox rows");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].update_id, 501);
    assert_eq!(rows[0].from_id, ALLOWED_ID);
    assert_eq!(rows[0].chat_id, CHAT_ID);
    assert_eq!(rows[0].text.as_deref(), Some("/status"));
    assert_eq!(rows[0].message_date, MESSAGE_DATE);
    assert_eq!(rows[0].status, InboxStatus::Dispatching);
    assert_eq!(rows[0].received_at, RECEIVED_AT);
    assert_eq!(rows[0].updated_at, RECEIVED_AT + 5);

    assert_eq!(store.get_session(CHAT_ID).expect("chat_state exists"), None);
    assert_eq!(
        store.active_run("ses_migrated").expect("runs table exists"),
        None
    );
    assert_eq!(store.get_run(1).expect("runs lookup"), None);
    assert!(
        store
            .insert_received(&entry(502, Some("/help"), RECEIVED_AT + 10))
            .expect("insert after migration")
    );
    drop(store);

    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 10);
    let inbox_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM inbox", [], |row| row.get(0))
        .expect("count inbox rows");
    assert_eq!(inbox_count, 2);

    let mut statement = conn
        .prepare("PRAGMA index_list(runs)")
        .expect("prepare index_list");
    let indexes: Vec<(String, i64)> = statement
        .query_map([], |row| Ok((row.get(1)?, row.get(4)?)))
        .expect("query index_list")
        .collect::<Result<_, _>>()
        .expect("collect indexes");
    assert!(
        indexes
            .iter()
            .any(|(name, partial)| name == "runs_one_active_per_session" && *partial == 1),
        "partial unique index missing: {indexes:?}"
    );
    drop(statement);
    drop(conn);

    let reopened = Store::open(&path).expect("reopen migrated database");
    assert_eq!(reopened.list_all().expect("list after reopen").len(), 2);
}

#[test]
fn chat_state_get_set_clear_and_validation() {
    let store = Store::open_in_memory().expect("open in-memory store");

    assert_eq!(store.get_session(CHAT_ID).expect("get missing"), None);
    assert!(!store.clear_session(CHAT_ID).expect("clear missing"));

    store
        .set_session(CHAT_ID, "ses_test_1")
        .expect("set session");
    assert_eq!(
        store.get_session(CHAT_ID).expect("get session"),
        Some("ses_test_1".to_owned())
    );

    store
        .set_session(CHAT_ID, "ses_test_2")
        .expect("replace session");
    assert_eq!(
        store.get_session(CHAT_ID).expect("get replaced session"),
        Some("ses_test_2".to_owned())
    );

    for invalid in ["", "   ", "\t\n"] {
        let error = store
            .set_session(CHAT_ID, invalid)
            .expect_err("blank session ID must be rejected");
        assert!(
            matches!(error, StoreError::InvalidInput(_)),
            "unexpected error: {error:?}"
        );
    }
    assert_eq!(
        store.get_session(CHAT_ID).expect("session unchanged"),
        Some("ses_test_2".to_owned())
    );

    assert!(store.clear_session(CHAT_ID).expect("clear session"));
    assert_eq!(store.get_session(CHAT_ID).expect("get cleared"), None);
    assert!(!store.clear_session(CHAT_ID).expect("clear twice"));
    assert_eq!(store.get_session(CHAT_ID).expect("still cleared"), None);

    assert_eq!(store.get_session(CHAT_ID + 1).expect("other chat"), None);
    store
        .set_session(CHAT_ID, "ses_test_3")
        .expect("set after clear");
    assert_eq!(
        store.get_session(CHAT_ID).expect("get after clear"),
        Some("ses_test_3".to_owned())
    );
}

#[test]
fn project_selection_crud_is_bounded_and_preserves_session_and_vice_versa() {
    let store = Store::open_in_memory().expect("open in-memory store");

    assert_eq!(
        store.get_project(CHAT_ID).expect("get missing project"),
        None
    );
    store
        .set_session(CHAT_ID, "ses_one")
        .expect("set session before project");
    store
        .set_project(CHAT_ID, "ghostlink")
        .expect("set project");
    assert_eq!(
        store.get_project(CHAT_ID).expect("get project"),
        Some("ghostlink".to_owned())
    );
    assert_eq!(
        store.get_session(CHAT_ID).expect("session preserved"),
        Some("ses_one".to_owned())
    );

    store
        .set_session(CHAT_ID, "ses_two")
        .expect("replace session");
    assert_eq!(
        store
            .get_project(CHAT_ID)
            .expect("project not clobbered by session"),
        Some("ghostlink".to_owned())
    );
    assert!(store.clear_session(CHAT_ID).expect("clear session"));
    assert_eq!(store.get_session(CHAT_ID).expect("session cleared"), None);
    assert_eq!(
        store
            .get_project(CHAT_ID)
            .expect("project not clobbered by clear"),
        Some("ghostlink".to_owned())
    );

    store
        .set_session(CHAT_ID, "ses_three")
        .expect("set session");
    store
        .set_project(CHAT_ID, "other-project")
        .expect("replace project preserves session");
    assert_eq!(
        store
            .get_session(CHAT_ID)
            .expect("session preserved on project replace"),
        Some("ses_three".to_owned())
    );
    assert_eq!(
        store.get_project(CHAT_ID).expect("project replaced"),
        Some("other-project".to_owned())
    );

    store
        .set_project_and_clear_session(CHAT_ID, "third-project")
        .expect("switch project and clear session atomically");
    assert_eq!(
        store.get_project(CHAT_ID).expect("project switched"),
        Some("third-project".to_owned())
    );
    assert_eq!(store.get_session(CHAT_ID).expect("session cleared"), None);
    assert_eq!(
        store.get_project(CHAT_ID + 1).expect("other chat project"),
        None
    );

    let max_name = "a".repeat(64);
    store
        .set_project_and_clear_session(CHAT_ID, &max_name)
        .expect("64-character project name accepted");
    assert_eq!(
        store.get_project(CHAT_ID).expect("max project"),
        Some(max_name)
    );
    for invalid in [
        "",
        "   ",
        "\t\n",
        "bad name",
        "bad\tname",
        "bad\nname",
        "bad\u{0007}name",
        &"a".repeat(65),
    ] {
        let error = store
            .set_project(CHAT_ID, invalid)
            .expect_err("invalid project name must be rejected");
        assert!(
            matches!(error, StoreError::InvalidInput(_)),
            "unexpected error for {invalid:?}: {error:?}"
        );
        let error = store
            .set_project_and_clear_session(CHAT_ID, invalid)
            .expect_err("invalid project switch must be rejected");
        assert!(
            matches!(error, StoreError::InvalidInput(_)),
            "unexpected error for {invalid:?}: {error:?}"
        );
    }
    assert_eq!(
        store.get_project(CHAT_ID).expect("project unchanged"),
        Some("a".repeat(64))
    );
    assert_eq!(store.get_session(CHAT_ID).expect("session unchanged"), None);
}

#[test]
fn chat_state_and_runs_persist_across_reopen() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let created = {
        let store = Store::open(&path).expect("open store");
        store
            .set_session(CHAT_ID, "ses_persisted")
            .expect("set session");
        store
            .create_run(CHAT_ID, "ses_persisted", Some("msg_persisted"), 2_000)
            .expect("create run")
    };
    assert_eq!(created.id, 1);

    let store = Store::open(&path).expect("reopen store");
    assert_eq!(
        store.get_session(CHAT_ID).expect("get session"),
        Some("ses_persisted".to_owned())
    );
    assert_eq!(
        store.get_run(created.id).expect("get run"),
        Some(created.clone())
    );
    assert_eq!(
        store.active_run("ses_persisted").expect("active run"),
        Some(created)
    );
    assert!(store.clear_session(CHAT_ID).expect("clear session"));
    drop(store);

    let store = Store::open(&path).expect("reopen cleared store");
    assert_eq!(
        store.get_session(CHAT_ID).expect("get cleared session"),
        None
    );
}

#[test]
fn runs_create_get_active_and_one_active_per_session() {
    let store = Store::open_in_memory().expect("open in-memory store");

    assert_eq!(store.get_run(999).expect("get missing run"), None);
    assert_eq!(
        store.active_run("ses_missing").expect("active missing"),
        None
    );

    let first = store
        .create_run(CHAT_ID, "ses_a", Some("msg_first"), 1_000)
        .expect("create first run");
    assert_eq!(first.id, 1);
    assert_eq!(first.chat_id, CHAT_ID);
    assert_eq!(first.session_id, "ses_a");
    assert_eq!(first.prompt_message_id.as_deref(), Some("msg_first"));
    assert_eq!(first.status, RunStatus::Running);
    assert_eq!(first.created_at, 1_000);
    assert_eq!(first.updated_at, 1_000);
    assert_eq!(store.get_run(1).expect("get first"), Some(first.clone()));
    assert_eq!(
        store.active_run("ses_a").expect("active first"),
        Some(first.clone())
    );

    let conflict = store
        .create_run(CHAT_ID, "ses_a", Some("msg_second"), 1_001)
        .expect_err("second active run for same session must fail");
    match conflict {
        StoreError::ActiveRunExists { session_id } => assert_eq!(session_id, "ses_a"),
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(store.get_run(2).expect("no conflicting row"), None);
    assert_eq!(store.active_run("ses_a").expect("still first"), Some(first));

    let other_session = store
        .create_run(CHAT_ID, "ses_b", None, 1_002)
        .expect("active run in another session is allowed");
    assert_eq!(other_session.id, 2);
    assert_eq!(other_session.session_id, "ses_b");
    assert_eq!(other_session.prompt_message_id, None);
    assert_eq!(
        store.active_run("ses_b").expect("active b"),
        Some(other_session.clone())
    );
    assert_eq!(store.get_run(2).expect("get second"), Some(other_session));

    for invalid in ["", "   "] {
        let error = store
            .create_run(CHAT_ID, invalid, None, 1_100)
            .expect_err("blank session ID must be rejected");
        assert!(
            matches!(error, StoreError::InvalidInput(_)),
            "unexpected error: {error:?}"
        );
        let error = store
            .active_run(invalid)
            .expect_err("blank session ID lookup must be rejected");
        assert!(
            matches!(error, StoreError::InvalidInput(_)),
            "unexpected error: {error:?}"
        );
    }
    let error = store
        .create_run(CHAT_ID, "ses_c", Some("  "), 1_100)
        .expect_err("blank prompt message ID must be rejected");
    assert!(
        matches!(error, StoreError::InvalidInput(_)),
        "unexpected error: {error:?}"
    );
    assert_eq!(store.active_run("ses_c").expect("no run created"), None);
}

#[test]
fn run_transitions_follow_core_state_machine_and_release_active_slot() {
    let store = Store::open_in_memory().expect("open in-memory store");
    let run = store
        .create_run(CHAT_ID, "ses_a", Some("msg_1"), 1_000)
        .expect("create run");

    assert!(
        store
            .transition_run(run.id, RunStatus::AwaitingInput, 1_100)
            .expect("running -> awaiting_input")
    );
    let awaiting = store.get_run(run.id).expect("get").expect("row exists");
    assert_eq!(awaiting.status, RunStatus::AwaitingInput);
    assert_eq!(awaiting.created_at, 1_000);
    assert_eq!(awaiting.updated_at, 1_100);
    assert_eq!(
        store.active_run("ses_a").expect("active awaiting"),
        Some(awaiting)
    );

    assert!(
        store
            .transition_run(run.id, RunStatus::Done, 1_150)
            .expect_err("awaiting_input -> done is not allowed")
            .to_string()
            .contains("awaiting_input")
    );
    assert_eq!(
        store.get_run(run.id).expect("get").expect("row").status,
        RunStatus::AwaitingInput
    );

    assert!(
        store
            .transition_run(run.id, RunStatus::Running, 1_200)
            .expect("awaiting_input -> running")
    );
    assert!(
        store
            .transition_run(run.id, RunStatus::Running, 1_250)
            .expect_err("self transition is not allowed")
            .to_string()
            .contains("running")
    );
    let unchanged = store.get_run(run.id).expect("get").expect("row");
    assert_eq!(unchanged.status, RunStatus::Running);
    assert_eq!(unchanged.updated_at, 1_200);

    assert!(
        store
            .transition_run(run.id, RunStatus::Done, 1_300)
            .expect("running -> done")
    );
    let done = store.get_run(run.id).expect("get").expect("row");
    assert_eq!(done.status, RunStatus::Done);
    assert_eq!(done.updated_at, 1_300);
    assert_eq!(store.active_run("ses_a").expect("no active run"), None);

    for next in [
        RunStatus::Running,
        RunStatus::AwaitingInput,
        RunStatus::Done,
        RunStatus::Failed,
        RunStatus::Aborted,
    ] {
        let error = store
            .transition_run(run.id, next, 1_400)
            .expect_err("terminal runs must not transition");
        match error {
            StoreError::InvalidRunTransition { from, to } => {
                assert_eq!(from, RunStatus::Done);
                assert_eq!(to, next);
            }
            other => panic!("unexpected error: {other:?}"),
        }
    }
    let done = store.get_run(run.id).expect("get").expect("row");
    assert_eq!(done.status, RunStatus::Done);
    assert_eq!(done.updated_at, 1_300);

    let second = store
        .create_run(CHAT_ID, "ses_a", Some("msg_2"), 1_500)
        .expect("new active run allowed after terminal state");
    assert_eq!(second.id, run.id + 1);
    assert_eq!(second.status, RunStatus::Running);
    assert_eq!(
        store.active_run("ses_a").expect("active second"),
        Some(second)
    );

    assert!(
        !store
            .transition_run(9_999, RunStatus::Done, 1_600)
            .expect("missing run returns false")
    );
}

#[test]
fn every_terminal_status_is_reachable_and_never_revives() {
    let store = Store::open_in_memory().expect("open store");
    let terminals = [RunStatus::Done, RunStatus::Failed, RunStatus::Aborted];
    for (index, terminal) in terminals.into_iter().enumerate() {
        let session = format!("ses_terminal_{index}");
        let run = store
            .create_run(CHAT_ID, &session, None, 100 + index as i64)
            .expect("create run");
        if terminal == RunStatus::Done {
            assert!(
                store
                    .transition_run(run.id, terminal, 200)
                    .expect("running -> done")
            );
        } else {
            assert!(
                store
                    .transition_run(run.id, terminal, 200)
                    .expect("running -> failed/aborted")
            );
        }
        assert_eq!(store.active_run(&session).expect("active"), None);
        for next in RunStatus::ALL {
            let error = store
                .transition_run(run.id, next, 300)
                .expect_err("terminal status must not transition");
            assert!(
                matches!(error, StoreError::InvalidRunTransition { from, .. } if from == terminal),
                "unexpected error: {error:?}"
            );
        }
        assert_eq!(
            store.get_run(run.id).expect("get").expect("row").status,
            terminal
        );
    }

    let awaiting = store
        .create_run(CHAT_ID, "ses_awaiting", None, 400)
        .expect("create");
    assert!(
        store
            .transition_run(awaiting.id, RunStatus::AwaitingInput, 401)
            .expect("running -> awaiting_input")
    );
    for next in [RunStatus::Done, RunStatus::AwaitingInput] {
        assert!(matches!(
            store.transition_run(awaiting.id, next, 402),
            Err(StoreError::InvalidRunTransition {
                from: RunStatus::AwaitingInput,
                ..
            })
        ));
    }
    assert!(
        store
            .transition_run(awaiting.id, RunStatus::Aborted, 403)
            .expect("awaiting_input -> aborted")
    );
    assert_eq!(store.active_run("ses_awaiting").expect("active"), None);
}

#[test]
fn run_database_constraints_enforce_active_uniqueness_and_status_check() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let _store = Store::open(&path).expect("create schema");
    }
    let conn = Connection::open(&path).expect("open raw database");
    conn.execute(
        "INSERT INTO runs (
             chat_id, session_id, prompt_message_id, status, created_at, updated_at
         ) VALUES (?1, 'ses_raw', NULL, 'running', 1, 1)",
        [CHAT_ID],
    )
    .expect("insert raw active run");

    let error = conn
        .execute(
            "INSERT INTO runs (
                 chat_id, session_id, prompt_message_id, status, created_at, updated_at
             ) VALUES (?1, 'ses_raw', NULL, 'awaiting_input', 2, 2)",
            [CHAT_ID],
        )
        .expect_err("partial unique index must reject a second active run");
    assert!(
        error.to_string().contains("UNIQUE constraint failed"),
        "{error}"
    );

    conn.execute(
        "INSERT INTO runs (
             chat_id, session_id, prompt_message_id, status, created_at, updated_at
         ) VALUES (?1, 'ses_raw', NULL, 'done', 3, 3)",
        [CHAT_ID],
    )
    .expect("terminal run in the same session is allowed");

    let error = conn
        .execute(
            "INSERT INTO runs (
                 chat_id, session_id, prompt_message_id, status, created_at, updated_at
             ) VALUES (?1, 'ses_raw', NULL, 'bogus', 4, 4)",
            [CHAT_ID],
        )
        .expect_err("status CHECK constraint must reject unknown statuses");
    assert!(
        error.to_string().contains("CHECK constraint failed"),
        "{error}"
    );

    let error = conn
        .execute(
            "UPDATE runs SET status = 'awaiting_input' WHERE status = 'done'",
            [],
        )
        .expect_err("reviving a terminal row while another active run exists must fail uniquely");
    assert!(
        error.to_string().contains("UNIQUE constraint failed"),
        "{error}"
    );
}

#[test]
fn run_record_debug_lists_safe_metadata_only() {
    let store = Store::open_in_memory().expect("open store");
    let record: RunRecord = store
        .create_run(CHAT_ID, "ses_debug", Some("msg_debug"), 777)
        .expect("create run");
    let rendered = format!("{record:?}");
    for expected in [
        "RunRecord",
        "ses_debug",
        "msg_debug",
        "Running",
        "777",
        "id",
        "chat_id",
        "status",
        "created_at",
        "updated_at",
    ] {
        assert!(
            rendered.contains(expected),
            "missing {expected}: {rendered}"
        );
    }
}

#[test]
fn active_runs_lists_all_active_sessions_and_excludes_terminal_runs() {
    let store = Store::open_in_memory().expect("open store");
    let running = store
        .create_run(CHAT_ID, "ses_running", Some("msg_1"), 100)
        .expect("create running run");
    let awaiting = store
        .create_run(CHAT_ID + 1, "ses_awaiting", Some("msg_2"), 200)
        .expect("create second run");
    assert!(
        store
            .transition_run(awaiting.id, RunStatus::AwaitingInput, 201)
            .expect("move to awaiting input")
    );
    let done = store
        .create_run(CHAT_ID + 2, "ses_done", Some("msg_3"), 300)
        .expect("create third run");
    assert!(
        store
            .transition_run(done.id, RunStatus::Done, 301)
            .expect("finish third run")
    );

    let active = store.active_runs().expect("list active runs");
    assert_eq!(active.len(), 2);
    assert_eq!(active[0].id, running.id);
    assert_eq!(active[0].status, RunStatus::Running);
    assert_eq!(active[1].id, awaiting.id);
    assert_eq!(active[1].status, RunStatus::AwaitingInput);
    assert_eq!(active[1].chat_id, CHAT_ID + 1);
    assert!(active.iter().all(|run| run.status.is_active()));

    store
        .transition_run(running.id, RunStatus::Failed, 400)
        .expect("finish running run");
    store
        .transition_run(awaiting.id, RunStatus::Aborted, 401)
        .expect("finish awaiting run");
    assert!(store.active_runs().expect("list active runs").is_empty());
}

const V2_SCHEMA: &str = r"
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

const V4_SCHEMA: &str = r"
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

fn pending_action(key: &str, chat_id: i64, from_id: u64, expires_at: i64) -> NewPendingAction {
    NewPendingAction {
        key: key.to_owned(),
        kind: PENDING_ACTION_KIND_BUSY_CHOICE.to_owned(),
        chat_id,
        from_id,
        session_id: Some("ses_pending".to_owned()),
        prompt_text: "sensitive pending prompt".to_owned(),
        message_id: None,
        permission: None,
        form_id: None,
        attachments: Vec::new(),
        created_at: 1_000,
        expires_at,
    }
}

fn permission_choice_action(
    key: &str,
    session_id: &str,
    request_id: &str,
    expires_at: i64,
) -> NewPendingAction {
    NewPendingAction {
        key: key.to_owned(),
        kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
        chat_id: CHAT_ID,
        from_id: ALLOWED_ID,
        session_id: Some(session_id.to_owned()),
        prompt_text: String::new(),
        message_id: None,
        permission: Some(PendingPermission {
            request_id: request_id.to_owned(),
            action: "shell".to_owned(),
            resources: vec!["printf 'sensitive permission command'".to_owned()],
            save: vec!["printf *".to_owned()],
        }),
        form_id: None,
        attachments: Vec::new(),
        created_at: 1_000,
        expires_at,
    }
}

fn queued_prompt(
    session_id: &str,
    prompt_message_id: &str,
    text: &str,
    priority: i64,
    created_at: i64,
) -> NewQueuedPrompt {
    NewQueuedPrompt {
        chat_id: CHAT_ID,
        session_id: session_id.to_owned(),
        prompt_text: text.to_owned(),
        prompt_message_id: prompt_message_id.to_owned(),
        priority,
        created_at,
        attachments: Vec::new(),
    }
}

#[test]
fn migrates_v2_database_in_place_preserving_all_rows_and_adds_v3_tables() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let conn = Connection::open(&path).expect("create v2 database");
        conn.execute_batch(V2_SCHEMA).expect("apply v2 schema");
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status, received_at,
                 updated_at
             ) VALUES (701, ?1, ?2, 'old inbox text', ?3, 'done', 100, 101)",
            params![
                i64::try_from(ALLOWED_ID).expect("id fits"),
                CHAT_ID,
                MESSAGE_DATE
            ],
        )
        .expect("insert v2 inbox");
        conn.execute(
            "INSERT INTO chat_state (chat_id, session_id, updated_at)
             VALUES (?1, 'ses_v2_preserved', 200)",
            [CHAT_ID],
        )
        .expect("insert v2 chat_state");
        conn.execute(
            "INSERT INTO runs (
                 chat_id, session_id, prompt_message_id, status, created_at, updated_at
             ) VALUES (?1, 'ses_v2_preserved', 'msg_v2', 'done', 300, 301)",
            [CHAT_ID],
        )
        .expect("insert v2 run");
        conn.pragma_update(None, "user_version", 2_i64)
            .expect("set v2 user_version");
    }

    let store = Store::open(&path).expect("migrate v2 to v3");
    assert_eq!(
        store.list_all().expect("inbox")[0].text.as_deref(),
        Some("old inbox text")
    );
    assert_eq!(
        store.get_session(CHAT_ID).expect("session"),
        Some("ses_v2_preserved".to_owned())
    );
    let run = store
        .get_run(1)
        .expect("run lookup")
        .expect("run preserved");
    assert_eq!(run.prompt_message_id.as_deref(), Some("msg_v2"));
    assert_eq!(run.status, RunStatus::Done);
    assert_eq!(
        store
            .get_pending_action("missing")
            .expect("pending table exists"),
        None
    );
    assert_eq!(
        store
            .queued_prompt_count("ses_v2_preserved")
            .expect("queue table exists"),
        0
    );
    drop(store);

    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 10);
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'index' AND name NOT LIKE 'sqlite_%'
             ORDER BY name",
        )
        .expect("prepare index list");
    let indexes: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .expect("query index list")
        .collect::<Result<_, _>>()
        .expect("collect indexes");
    assert!(indexes.contains(&"pending_actions_expires_at".to_owned()));
    assert!(indexes.contains(&"queued_prompts_next".to_owned()));
    assert!(indexes.contains(&"runs_one_active_per_session".to_owned()));
}

#[test]
fn pending_action_is_taken_once_with_ttl_and_bound_to_user_and_chat() {
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    let store = Store::open_in_memory().expect("open store");
    let created = store
        .create_pending_action(&pending_action(KEY, CHAT_ID, ALLOWED_ID, 2_000))
        .expect("create pending action");
    assert_eq!(created.consumed_at, None);
    assert_eq!(
        store.get_pending_action(KEY).expect("get").expect("row"),
        created
    );

    let duplicate = store
        .create_pending_action(&pending_action(KEY, CHAT_ID, ALLOWED_ID, 2_000))
        .expect_err("duplicate key must be rejected");
    assert!(matches!(duplicate, StoreError::PendingActionExists));
    assert!(!duplicate.to_string().contains(KEY));

    // Wrong user and wrong chat do not consume the row.
    assert_eq!(
        store
            .take_pending_action(KEY, ALLOWED_ID + 1, CHAT_ID, 1_500)
            .expect("wrong user"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .take_pending_action(KEY, ALLOWED_ID, CHAT_ID + 1, 1_500)
            .expect("wrong chat"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .get_pending_action(KEY)
            .expect("get")
            .expect("row")
            .consumed_at,
        None,
        "wrong user/chat must not mutate the row"
    );
    assert_eq!(
        store
            .take_pending_action(
                "ffffffffffffffffffffffffffffffff",
                ALLOWED_ID,
                CHAT_ID,
                1_500
            )
            .expect("missing"),
        TakePendingAction::NotFoundOrUnauthorized
    );

    let taken = match store
        .take_pending_action(KEY, ALLOWED_ID, CHAT_ID, 1_500)
        .expect("correct user")
    {
        TakePendingAction::Taken(action) => action,
        other => panic!("expected taken, got {other:?}"),
    };
    assert_eq!(taken.key, KEY);
    assert_eq!(taken.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(taken.chat_id, CHAT_ID);
    assert_eq!(taken.from_id, ALLOWED_ID);
    assert_eq!(taken.session_id.as_deref(), Some("ses_pending"));
    assert_eq!(taken.prompt_text, "sensitive pending prompt");
    assert_eq!(taken.consumed_at, Some(1_500));
    assert_eq!(
        store
            .get_pending_action(KEY)
            .expect("get")
            .expect("row")
            .consumed_at,
        Some(1_500)
    );

    assert_eq!(
        store
            .take_pending_action(KEY, ALLOWED_ID, CHAT_ID, 1_600)
            .expect("second take must fail"),
        TakePendingAction::NotFoundOrUnauthorized,
        "double click must not consume or return the action again"
    );
    assert_eq!(
        store
            .get_pending_action(KEY)
            .expect("get")
            .expect("row")
            .consumed_at,
        Some(1_500),
        "failed second take must not alter consumed_at"
    );
}

#[test]
fn pending_action_expiry_is_enforced_without_consuming_and_boundaries_are_consistent() {
    let store = Store::open_in_memory().expect("open store");
    let expired_key = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    store
        .create_pending_action(&pending_action(expired_key, CHAT_ID, ALLOWED_ID, 1_500))
        .expect("create");
    assert_eq!(
        store
            .take_pending_action(expired_key, ALLOWED_ID, CHAT_ID, 1_500)
            .expect("boundary expires_at == now"),
        TakePendingAction::Expired
    );
    assert_eq!(
        store
            .take_pending_action(expired_key, ALLOWED_ID, CHAT_ID, 1_501)
            .expect("after expiry"),
        TakePendingAction::Expired
    );
    assert_eq!(
        store
            .take_pending_action(expired_key, ALLOWED_ID + 1, CHAT_ID, 1_501)
            .expect("wrong user on expired row"),
        TakePendingAction::NotFoundOrUnauthorized,
        "wrong user must not learn whether a key exists or is expired"
    );
    assert_eq!(
        store
            .get_pending_action(expired_key)
            .expect("get")
            .expect("row")
            .consumed_at,
        None,
        "expired rows are not consumed"
    );

    let boundary_key = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    store
        .create_pending_action(&pending_action(boundary_key, CHAT_ID, ALLOWED_ID, 1_500))
        .expect("create");
    assert!(matches!(
        store
            .take_pending_action(boundary_key, ALLOWED_ID, CHAT_ID, 1_499)
            .expect("one second before expiry"),
        TakePendingAction::Taken(_)
    ));
}

#[test]
fn pending_action_validation_and_debug_redaction() {
    const KEY: &str = "0123456789abcdef0123456789abcdef";
    let store = Store::open_in_memory().expect("open store");
    let mut action = pending_action(KEY, CHAT_ID, ALLOWED_ID, 2_000);
    let new_debug = format!("{action:?}");
    assert!(new_debug.contains("[REDACTED]"), "{new_debug}");
    assert!(!new_debug.contains(KEY), "{new_debug}");
    assert!(
        !new_debug.contains("sensitive pending prompt"),
        "{new_debug}"
    );

    for (field, invalid) in [("key", "   "), ("kind", ""), ("prompt", "  ")] {
        let mut invalid_action = action.clone();
        match field {
            "key" => invalid_action.key = invalid.to_owned(),
            "kind" => invalid_action.kind = invalid.to_owned(),
            "prompt" => invalid_action.prompt_text = invalid.to_owned(),
            _ => unreachable!(),
        }
        let error = store
            .create_pending_action(&invalid_action)
            .expect_err("blank pending field must be rejected");
        assert!(matches!(error, StoreError::InvalidInput(_)), "{error:?}");
    }
    action.session_id = Some("   ".to_owned());
    assert!(matches!(
        store.create_pending_action(&action),
        Err(StoreError::InvalidInput(_))
    ));
    action.session_id = None;
    action.from_id = u64::MAX;
    assert!(matches!(
        store.create_pending_action(&action),
        Err(StoreError::SenderIdOutOfRange)
    ));

    action.from_id = ALLOWED_ID;
    let created = store.create_pending_action(&action).expect("create");
    let debug = format!("{created:?}");
    assert!(debug.contains("[REDACTED]"), "{debug}");
    assert!(!debug.contains(KEY), "{debug}");
    assert!(!debug.contains("sensitive pending prompt"), "{debug}");
    let taken = store
        .take_pending_action(KEY, ALLOWED_ID, CHAT_ID, 1_500)
        .expect("take");
    let debug = format!("{taken:?}");
    assert!(!debug.contains(KEY), "{debug}");
    assert!(!debug.contains("sensitive pending prompt"), "{debug}");
}

#[test]
fn queued_prompts_dispatch_by_priority_then_fifo_and_are_isolated_by_session() {
    let store = Store::open_in_memory().expect("open store");
    let first = store
        .enqueue_prompt(&queued_prompt("ses_a", "msg_a1", "first a", 0, 10))
        .expect("enqueue a1");
    let second = store
        .enqueue_prompt(&queued_prompt("ses_a", "msg_a2", "second a", 0, 11))
        .expect("enqueue a2");
    let urgent = store
        .enqueue_prompt(&queued_prompt("ses_a", "msg_a3", "urgent a", 1, 12))
        .expect("enqueue urgent");
    let other = store
        .enqueue_prompt(&queued_prompt("ses_b", "msg_b1", "first b", 5, 13))
        .expect("enqueue b");
    assert_eq!(first.id, 1);
    assert_eq!(second.id, 2);
    assert_eq!(urgent.id, 3);
    assert_eq!(other.id, 4);
    assert_eq!(store.queued_prompt_count("ses_a").expect("count"), 3);
    assert_eq!(store.queued_prompt_count("ses_b").expect("count"), 1);

    let order: Vec<String> = store
        .list_queued_prompts("ses_a")
        .expect("list")
        .into_iter()
        .map(|prompt| prompt.prompt_text)
        .collect();
    assert_eq!(order, ["urgent a", "first a", "second a"]);

    let next = |session: &str| -> Option<QueuedPrompt> {
        store.dequeue_next_prompt(session).expect("dequeue")
    };
    assert_eq!(next("ses_a").expect("1").prompt_message_id, "msg_a3");
    assert_eq!(next("ses_a").expect("2").prompt_message_id, "msg_a1");
    assert_eq!(next("ses_a").expect("3").prompt_message_id, "msg_a2");
    assert_eq!(next("ses_a"), None, "queue is empty after draining");
    assert_eq!(store.queued_prompt_count("ses_a").expect("count"), 0);

    let isolated = next("ses_b").expect("session isolation");
    assert_eq!(isolated.prompt_message_id, "msg_b1");
    assert_eq!(isolated.priority, 5);
    assert_eq!(next("ses_b"), None);
}

#[test]
fn queued_prompts_clear_and_validation_and_debug_redaction() {
    const SECRET: &str = "sensitive queued prompt body";
    let store = Store::open_in_memory().expect("open store");
    let new_prompt = queued_prompt("ses_clear", "msg_clear_1", SECRET, 0, 10);
    let new_debug = format!("{new_prompt:?}");
    assert!(new_debug.contains("[REDACTED]"), "{new_debug}");
    assert!(!new_debug.contains(SECRET), "{new_debug}");

    let stored = store.enqueue_prompt(&new_prompt).expect("enqueue");
    let stored_debug = format!("{stored:?}");
    assert!(stored_debug.contains("[REDACTED]"), "{stored_debug}");
    assert!(!stored_debug.contains(SECRET), "{stored_debug}");
    store
        .enqueue_prompt(&queued_prompt("ses_clear", "msg_clear_2", "second", 0, 11))
        .expect("enqueue 2");
    store
        .enqueue_prompt(&queued_prompt("ses_other", "msg_other", "other", 0, 12))
        .expect("enqueue other");

    assert_eq!(store.clear_queued_prompts("ses_clear").expect("clear"), 2);
    assert_eq!(
        store
            .clear_queued_prompts("ses_clear")
            .expect("clear again"),
        0
    );
    assert_eq!(store.queued_prompt_count("ses_clear").expect("count"), 0);
    assert_eq!(store.queued_prompt_count("ses_other").expect("count"), 1);

    for invalid in [
        queued_prompt("   ", "msg_x", "text", 0, 1),
        queued_prompt("ses_x", "   ", "text", 0, 1),
        queued_prompt("ses_x", "msg_x", "  ", 0, 1),
    ] {
        let error = store
            .enqueue_prompt(&invalid)
            .expect_err("invalid queued prompt must be rejected");
        assert!(matches!(error, StoreError::InvalidInput(_)), "{error:?}");
    }
    for method in [
        store.dequeue_next_prompt("   "),
        store.clear_queued_prompts("   ").map(|_| None),
        store.queued_prompt_count("   ").map(|_| None),
        store.list_queued_prompts("   ").map(|_| None),
    ] {
        assert!(matches!(method, Err(StoreError::InvalidInput(_))));
    }
}

const V3_SCHEMA: &str = r"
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

#[test]
fn migrates_v3_database_in_place_preserving_busy_pending_actions_and_queued_prompts() {
    const LEGACY_KEY: &str = "0123456789abcdef0123456789abcdef";
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let conn = Connection::open(&path).expect("create v3 database");
        conn.execute_batch(V3_SCHEMA).expect("apply v3 schema");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at, expires_at,
                 consumed_at
             ) VALUES (?1, 'busy_choice', ?2, ?3, 'ses_legacy', 'legacy prompt', 100, 400, NULL)",
            params![
                LEGACY_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert v3 pending action");
        conn.execute(
            "INSERT INTO queued_prompts (
                 chat_id, session_id, prompt_text, prompt_message_id, priority, created_at
             ) VALUES (?1, 'ses_legacy', 'legacy queued prompt', 'msg_legacy', 1, 110)",
            [CHAT_ID],
        )
        .expect("insert v3 queued prompt");
        conn.pragma_update(None, "user_version", 3_i64)
            .expect("set v3 user_version");
    }

    let store = Store::open(&path).expect("migrate v3 to v4");
    let migrated = store
        .get_pending_action(LEGACY_KEY)
        .expect("pending lookup")
        .expect("legacy pending action preserved");
    assert_eq!(migrated.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(migrated.prompt_text, "legacy prompt");
    assert_eq!(migrated.message_id, None);
    assert_eq!(migrated.permission, None);
    assert_eq!(migrated.consumed_at, None);
    assert_eq!(store.queued_prompt_count("ses_legacy").expect("count"), 1);
    let queued = store
        .list_queued_prompts("ses_legacy")
        .expect("list queued");
    assert_eq!(queued[0].prompt_text, "legacy queued prompt");
    assert_eq!(queued[0].priority, 1);

    let permission = store
        .create_pending_action(&permission_choice_action(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "ses_legacy",
            "per_new_request",
            2_000,
        ))
        .expect("create permission action on migrated schema");
    assert!(permission.permission.is_some());
    assert_eq!(
        store
            .list_unconsumed_permission_actions()
            .expect("list permissions")
            .len(),
        1
    );

    drop(store);
    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(SCHEMA_VERSION, 10);
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'index' AND name NOT LIKE 'sqlite_%'
             ORDER BY name",
        )
        .expect("prepare index list");
    let indexes: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .expect("query index list")
        .collect::<Result<_, _>>()
        .expect("collect indexes");
    assert!(indexes.contains(&"pending_actions_expires_at".to_owned()));
    assert!(indexes.contains(&"pending_actions_permission_request".to_owned()));
    assert!(indexes.contains(&"pending_actions_one_active_permission".to_owned()));
    assert!(indexes.contains(&"queued_prompts_next".to_owned()));
    assert!(indexes.contains(&"runs_one_active_per_session".to_owned()));
}

#[test]
fn permission_pending_action_round_trips_redacts_and_enforces_context_and_uniqueness() {
    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const OTHER_KEY: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    const REQUEST: &str = "per_request_1";
    let store = Store::open_in_memory().expect("open store");
    assert!(is_permission_action_kind(
        PENDING_ACTION_KIND_PERMISSION_CHOICE
    ));
    assert!(is_permission_action_kind(
        PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM
    ));
    assert!(!is_permission_action_kind(PENDING_ACTION_KIND_BUSY_CHOICE));

    let mut new_action = permission_choice_action(KEY, "ses_perm", REQUEST, 2_000);
    new_action.message_id = Some(77);
    let new_debug = format!("{new_action:?}");
    assert!(new_debug.contains("[REDACTED]"), "{new_debug}");
    assert!(!new_debug.contains(KEY), "{new_debug}");
    assert!(
        !new_debug.contains("sensitive permission command"),
        "{new_debug}"
    );
    assert!(!new_debug.contains("printf *"), "{new_debug}");

    let created = store
        .create_pending_action(&new_action)
        .expect("create permission action");
    assert_eq!(created.message_id, Some(77));
    assert_eq!(
        created.permission,
        Some(PendingPermission {
            request_id: REQUEST.to_owned(),
            action: "shell".to_owned(),
            resources: vec!["printf 'sensitive permission command'".to_owned()],
            save: vec!["printf *".to_owned()],
        })
    );
    assert_eq!(
        store.get_pending_action(KEY).expect("get"),
        Some(created.clone())
    );
    let created_debug = format!("{created:?}");
    let permission_debug = format!("{:?}", created.permission.as_ref().expect("permission"));
    for rendered in [&created_debug, &permission_debug] {
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(!rendered.contains(KEY), "{rendered}");
        assert!(
            !rendered.contains("sensitive permission command"),
            "{rendered}"
        );
        assert!(!rendered.contains("printf *"), "{rendered}");
    }

    let mut duplicate_key = new_action.clone();
    duplicate_key
        .permission
        .as_mut()
        .expect("permission")
        .request_id = "per_other".to_owned();
    assert!(matches!(
        store.create_pending_action(&duplicate_key),
        Err(StoreError::PendingActionExists)
    ));
    let mut duplicate_request = permission_choice_action(OTHER_KEY, "ses_perm", REQUEST, 2_000);
    duplicate_request.created_at = 1_100;
    assert!(matches!(
        store.create_pending_action(&duplicate_request),
        Err(StoreError::PendingActionExists)
    ));

    let mut missing_permission = new_action.clone();
    missing_permission.key = OTHER_KEY.to_owned();
    missing_permission.permission = None;
    assert!(matches!(
        store.create_pending_action(&missing_permission),
        Err(StoreError::InvalidInput(_))
    ));
    let mut busy_with_permission = pending_action(OTHER_KEY, CHAT_ID, ALLOWED_ID, 2_000);
    busy_with_permission.permission = new_action.permission.clone();
    assert!(matches!(
        store.create_pending_action(&busy_with_permission),
        Err(StoreError::InvalidInput(_))
    ));
    let mut bad_message_id = new_action.clone();
    bad_message_id.key = OTHER_KEY.to_owned();
    bad_message_id
        .permission
        .as_mut()
        .expect("permission")
        .request_id = "per_other_2".to_owned();
    bad_message_id.message_id = Some(0);
    assert!(matches!(
        store.create_pending_action(&bad_message_id),
        Err(StoreError::InvalidInput(_))
    ));
    let mut blank_request = new_action.clone();
    blank_request.key = OTHER_KEY.to_owned();
    blank_request
        .permission
        .as_mut()
        .expect("permission")
        .request_id = "   ".to_owned();
    assert!(matches!(
        store.create_pending_action(&blank_request),
        Err(StoreError::InvalidInput(_))
    ));
    let mut blank_action = new_action.clone();
    blank_action.key = OTHER_KEY.to_owned();
    blank_action
        .permission
        .as_mut()
        .expect("permission")
        .request_id = "per_other_3".to_owned();
    blank_action.permission.as_mut().expect("permission").action = String::new();
    assert!(matches!(
        store.create_pending_action(&blank_action),
        Err(StoreError::InvalidInput(_))
    ));

    assert!(store.permission_request_seen(REQUEST).expect("seen"));
    assert!(
        !store
            .permission_request_seen("per_unknown")
            .expect("not seen")
    );
    assert!(matches!(
        store.permission_request_seen("   "),
        Err(StoreError::InvalidInput(_))
    ));

    let taken = store
        .take_pending_action_for_kind(
            KEY,
            ALLOWED_ID,
            CHAT_ID,
            1_500,
            PENDING_ACTION_KIND_PERMISSION_CHOICE,
        )
        .expect("take permission");
    assert!(matches!(taken, TakePendingAction::Taken(_)));
    // Consumed initial action releases the unique active-request slot so the
    // Always confirmation action can use the same request ID.
    let confirm = NewPendingAction {
        key: OTHER_KEY.to_owned(),
        kind: PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM.to_owned(),
        chat_id: CHAT_ID,
        from_id: ALLOWED_ID,
        session_id: Some("ses_perm".to_owned()),
        prompt_text: String::new(),
        message_id: None,
        permission: new_action.permission.clone(),
        form_id: new_action.form_id.clone(),
        created_at: 1_600,
        expires_at: 2_000,
        attachments: Vec::new(),
    };
    store
        .create_pending_action(&confirm)
        .expect("create always confirmation after initial consumed");
    assert!(store.permission_request_seen(REQUEST).expect("seen"));
    assert!(
        store
            .set_pending_action_message_id(OTHER_KEY, 88)
            .expect("set message id")
    );
    assert_eq!(
        store
            .get_pending_action(OTHER_KEY)
            .expect("get")
            .expect("row")
            .message_id,
        Some(88)
    );
    assert!(
        !store
            .set_pending_action_message_id("cccccccccccccccccccccccccccccccc", 89)
            .expect("missing key")
    );
    assert!(matches!(
        store.set_pending_action_message_id(OTHER_KEY, 0),
        Err(StoreError::InvalidInput(_))
    ));
}

#[test]
fn permission_callbacks_are_bound_to_kind_user_chat_once_and_ttl() {
    const BUSY_KEY: &str = "11111111111111111111111111111111";
    const PERM_KEY: &str = "22222222222222222222222222222222";
    const EXPIRED_KEY: &str = "33333333333333333333333333333333";
    let store = Store::open_in_memory().expect("open store");
    store
        .create_pending_action(&pending_action(BUSY_KEY, CHAT_ID, ALLOWED_ID, 2_000))
        .expect("create busy");
    store
        .create_pending_action(&permission_choice_action(
            PERM_KEY, "ses_perm", "per_perm", 2_000,
        ))
        .expect("create permission");
    store
        .create_pending_action(&permission_choice_action(
            EXPIRED_KEY,
            "ses_perm",
            "per_expired",
            2_000,
        ))
        .expect("create expiring permission");

    // Wrong action prefix never consumes another kind.
    assert_eq!(
        store
            .take_pending_action_for_kind(
                BUSY_KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_500,
                PENDING_ACTION_KIND_PERMISSION_CHOICE,
            )
            .expect("wrong prefix for busy"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .take_pending_action_for_kind(
                PERM_KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_500,
                PENDING_ACTION_KIND_BUSY_CHOICE,
            )
            .expect("wrong prefix for permission"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .get_pending_action(BUSY_KEY)
            .expect("busy row")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(PERM_KEY)
            .expect("permission row")
            .expect("exists")
            .consumed_at,
        None
    );

    // Wrong user and wrong chat are rejected without consuming.
    for (from_id, chat_id) in [(ALLOWED_ID + 1, CHAT_ID), (ALLOWED_ID, CHAT_ID + 1)] {
        assert_eq!(
            store
                .take_pending_action_for_kind(
                    PERM_KEY,
                    from_id,
                    chat_id,
                    1_500,
                    PENDING_ACTION_KIND_PERMISSION_CHOICE,
                )
                .expect("wrong binding"),
            TakePendingAction::NotFoundOrUnauthorized
        );
    }
    assert_eq!(
        store
            .get_pending_action(PERM_KEY)
            .expect("permission row")
            .expect("exists")
            .consumed_at,
        None
    );

    // Expiry is checked without consuming; once claimed by the user it cannot
    // be claimed again or by expiry.
    assert_eq!(
        store
            .take_pending_action_for_kind(
                EXPIRED_KEY,
                ALLOWED_ID,
                CHAT_ID,
                2_000,
                PENDING_ACTION_KIND_PERMISSION_CHOICE,
            )
            .expect("expired boundary"),
        TakePendingAction::Expired
    );
    assert_eq!(
        store
            .get_pending_action(EXPIRED_KEY)
            .expect("expired row")
            .expect("exists")
            .consumed_at,
        None
    );
    assert!(matches!(
        store
            .take_pending_action_for_kind(
                PERM_KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_500,
                PENDING_ACTION_KIND_PERMISSION_CHOICE,
            )
            .expect("first take"),
        TakePendingAction::Taken(_)
    ));
    assert_eq!(
        store
            .take_pending_action_for_kind(
                PERM_KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_501,
                PENDING_ACTION_KIND_PERMISSION_CHOICE,
            )
            .expect("double take"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .take_expired_permission_action(PERM_KEY, 2_001)
            .expect("claim consumed permission"),
        None
    );

    assert!(matches!(
        store
            .take_pending_action_for_kind(
                BUSY_KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_500,
                PENDING_ACTION_KIND_BUSY_CHOICE,
            )
            .expect("busy still untouched"),
        TakePendingAction::Taken(_)
    ));
    assert!(matches!(
        store.take_pending_action_for_kind(BUSY_KEY, ALLOWED_ID, CHAT_ID, 1_500, "  "),
        Err(StoreError::InvalidInput(_))
    ));
}

#[test]
fn expired_permission_claim_is_atomic_and_never_touches_busy_choice() {
    const BUSY_KEY: &str = "44444444444444444444444444444444";
    const NOT_EXPIRED_KEY: &str = "55555555555555555555555555555555";
    const EXPIRED_KEY: &str = "66666666666666666666666666666666";
    const USER_TAKEN_KEY: &str = "77777777777777777777777777777777";
    let store = Store::open_in_memory().expect("open store");
    store
        .create_pending_action(&pending_action(BUSY_KEY, CHAT_ID, ALLOWED_ID, 2_000))
        .expect("busy");
    store
        .create_pending_action(&permission_choice_action(
            NOT_EXPIRED_KEY,
            "ses_a",
            "per_not_expired",
            2_000,
        ))
        .expect("not expired");
    store
        .create_pending_action(&permission_choice_action(
            EXPIRED_KEY,
            "ses_a",
            "per_expired",
            2_000,
        ))
        .expect("expired");
    store
        .create_pending_action(&permission_choice_action(
            USER_TAKEN_KEY,
            "ses_b",
            "per_user_taken",
            1_500,
        ))
        .expect("user taken");

    // Busy choice never expires through the permission claim and stays
    // unconsumed for its generic expired take behavior.
    assert_eq!(
        store
            .take_expired_permission_action(BUSY_KEY, 9_999)
            .expect("busy claim"),
        None
    );
    assert_eq!(
        store
            .get_pending_action(BUSY_KEY)
            .expect("busy row")
            .expect("exists")
            .consumed_at,
        None
    );

    // Not yet expired: claim returns none and leaves row untouched.
    assert_eq!(
        store
            .take_expired_permission_action(NOT_EXPIRED_KEY, 1_999)
            .expect("not expired"),
        None
    );

    // User takes one before expiry; expiry claim cannot take it afterwards.
    assert!(matches!(
        store
            .take_pending_action_for_kind(
                USER_TAKEN_KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_400,
                PENDING_ACTION_KIND_PERMISSION_CHOICE,
            )
            .expect("user take"),
        TakePendingAction::Taken(_)
    ));
    assert_eq!(
        store
            .take_expired_permission_action(USER_TAKEN_KEY, 1_500)
            .expect("expiry after user take"),
        None
    );

    // Expired unconsumed row: explicit take reports Expired without consuming,
    // then the atomic expiry claim succeeds exactly once.
    assert_eq!(
        store
            .take_pending_action_for_kind(
                EXPIRED_KEY,
                ALLOWED_ID,
                CHAT_ID,
                2_000,
                PENDING_ACTION_KIND_PERMISSION_CHOICE,
            )
            .expect("expired take"),
        TakePendingAction::Expired
    );
    let claimed = store
        .take_expired_permission_action(EXPIRED_KEY, 2_000)
        .expect("claim")
        .expect("claimed expired permission");
    assert_eq!(claimed.consumed_at, Some(2_000));
    assert_eq!(
        claimed.permission.expect("context").request_id,
        "per_expired"
    );
    assert_eq!(
        store
            .take_expired_permission_action(EXPIRED_KEY, 2_000)
            .expect("double claim"),
        None
    );
    assert_eq!(
        store
            .take_pending_action_for_kind(
                EXPIRED_KEY,
                ALLOWED_ID,
                CHAT_ID,
                2_001,
                PENDING_ACTION_KIND_PERMISSION_CHOICE,
            )
            .expect("take after expiry claim"),
        TakePendingAction::NotFoundOrUnauthorized
    );

    // Unconsumed permission list includes only active permission rows, never
    // consumed ones or busy choices.
    let remaining: Vec<String> = store
        .list_unconsumed_permission_actions()
        .expect("list")
        .into_iter()
        .map(|action| action.key)
        .collect();
    assert_eq!(remaining, [NOT_EXPIRED_KEY.to_owned()]);
}

#[test]
fn invalidate_permission_actions_by_session_and_request_clears_only_permission_kinds() {
    const BUSY_S1: &str = "88888888888888888888888888888881";
    const PERM_A: &str = "88888888888888888888888888888882";
    const PERM_B: &str = "88888888888888888888888888888883";
    const CONFIRM_C: &str = "88888888888888888888888888888884";
    const PERM_OTHER_SESSION: &str = "88888888888888888888888888888885";
    const BUSY_S2: &str = "88888888888888888888888888888886";
    let store = Store::open_in_memory().expect("open store");
    let mut busy_s1 = pending_action(BUSY_S1, CHAT_ID, ALLOWED_ID, 2_000);
    busy_s1.session_id = Some("ses_s1".to_owned());
    store.create_pending_action(&busy_s1).expect("busy s1");
    store
        .create_pending_action(&permission_choice_action(PERM_A, "ses_s1", "per_a", 2_000))
        .expect("perm a");
    store
        .create_pending_action(&permission_choice_action(PERM_B, "ses_s1", "per_b", 2_000))
        .expect("perm b");
    let mut confirm_c = permission_choice_action(CONFIRM_C, "ses_s1", "per_c", 2_000);
    confirm_c.kind = PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM.to_owned();
    store.create_pending_action(&confirm_c).expect("confirm c");
    store
        .create_pending_action(&permission_choice_action(
            PERM_OTHER_SESSION,
            "ses_s2",
            "per_d",
            2_000,
        ))
        .expect("perm other session");
    let mut busy_s2 = pending_action(BUSY_S2, CHAT_ID, ALLOWED_ID, 2_000);
    busy_s2.session_id = Some("ses_s2".to_owned());
    store.create_pending_action(&busy_s2).expect("busy s2");
    store
        .enqueue_prompt(&queued_prompt("ses_s1", "msg_q1", "queued", 0, 100))
        .expect("queued");

    let invalidated = store
        .invalidate_pending_permissions_for_session("ses_s1", 1_500)
        .expect("invalidate session");
    let keys: Vec<&str> = invalidated
        .iter()
        .map(|action| action.key.as_str())
        .collect();
    assert_eq!(keys, [PERM_A, PERM_B, CONFIRM_C]);
    for action in &invalidated {
        assert_eq!(action.consumed_at, Some(1_500));
    }
    assert_eq!(
        store
            .invalidate_pending_permissions_for_session("ses_s1", 1_600)
            .expect("second invalidate"),
        Vec::new()
    );
    for key in [PERM_A, PERM_B, CONFIRM_C] {
        assert_eq!(
            store
                .get_pending_action(key)
                .expect("get")
                .expect("exists")
                .consumed_at,
            Some(1_500)
        );
    }
    assert_eq!(
        store
            .get_pending_action(BUSY_S1)
            .expect("busy s1 row")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(BUSY_S2)
            .expect("busy s2 row")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(PERM_OTHER_SESSION)
            .expect("other permission")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store.queued_prompt_count("ses_s1").expect("queued count"),
        1
    );

    let by_request = store
        .invalidate_pending_permissions_for_request("per_d", 1_700)
        .expect("invalidate request");
    assert_eq!(by_request.len(), 1);
    assert_eq!(by_request[0].key, PERM_OTHER_SESSION);
    assert_eq!(by_request[0].consumed_at, Some(1_700));
    assert!(
        store
            .invalidate_pending_permissions_for_request("per_d", 1_800)
            .expect("second request invalidation")
            .is_empty()
    );
    assert!(store.permission_request_seen("per_d").expect("seen"));
    assert!(matches!(
        store.invalidate_pending_permissions_for_session("   ", 1_900),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.invalidate_pending_permissions_for_request("   ", 1_900),
        Err(StoreError::InvalidInput(_))
    ));

    // Busy-choice action remains usable after permission cleanup.
    assert!(matches!(
        store
            .take_pending_action_for_kind(
                BUSY_S1,
                ALLOWED_ID,
                CHAT_ID,
                1_900,
                PENDING_ACTION_KIND_BUSY_CHOICE,
            )
            .expect("busy take"),
        TakePendingAction::Taken(_)
    ));
}

#[test]
fn invalidate_single_permission_action_checks_kind_session_and_one_time() {
    const PERM_A: &str = "77777777777777777777777777777771";
    const PERM_B: &str = "77777777777777777777777777777772";
    const BUSY: &str = "77777777777777777777777777777773";
    let store = Store::open_in_memory().expect("open store");
    store
        .create_pending_action(&permission_choice_action(
            PERM_A,
            "ses_s1",
            "per_target",
            2_000,
        ))
        .expect("perm a");
    store
        .create_pending_action(&permission_choice_action(
            PERM_B, "ses_s1", "per_keep", 2_000,
        ))
        .expect("perm b");
    let mut busy = pending_action(BUSY, CHAT_ID, ALLOWED_ID, 2_000);
    busy.session_id = Some("ses_s1".to_owned());
    store.create_pending_action(&busy).expect("busy");

    assert!(
        store
            .invalidate_pending_permission_action_for_session(PERM_A, "ses_other", 1_500)
            .expect("wrong session")
            .is_none()
    );
    assert!(
        store
            .invalidate_pending_permission_action_for_session(BUSY, "ses_s1", 1_500)
            .expect("busy kind")
            .is_none()
    );
    assert_eq!(
        store
            .get_pending_action(PERM_A)
            .expect("get")
            .expect("exists")
            .consumed_at,
        None
    );
    let invalidated = store
        .invalidate_pending_permission_action_for_session(PERM_A, "ses_s1", 1_600)
        .expect("invalidate")
        .expect("consumed");
    assert_eq!(invalidated.key, PERM_A);
    assert_eq!(invalidated.consumed_at, Some(1_600));
    assert!(
        store
            .invalidate_pending_permission_action_for_session(PERM_A, "ses_s1", 1_700)
            .expect("second invalidate")
            .is_none()
    );
    assert_eq!(
        store
            .get_pending_action(PERM_B)
            .expect("get b")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(BUSY)
            .expect("get busy")
            .expect("exists")
            .consumed_at,
        None
    );
    assert!(matches!(
        store.invalidate_pending_permission_action_for_session("   ", "ses_s1", 1_800),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.invalidate_pending_permission_action_for_session(PERM_B, "   ", 1_800),
        Err(StoreError::InvalidInput(_))
    ));
}

#[test]
fn claim_expired_permission_action_consumes_session_siblings_atomically() {
    const PERM_A: &str = "99999999999999999999999999999991";
    const PERM_B: &str = "99999999999999999999999999999992";
    const PERM_OTHER: &str = "99999999999999999999999999999993";
    const BUSY: &str = "99999999999999999999999999999994";
    let store = Store::open_in_memory().expect("open store");
    store
        .create_pending_action(&permission_choice_action(
            PERM_A,
            "ses_s1",
            "per_claim_a",
            2_000,
        ))
        .expect("perm a");
    store
        .create_pending_action(&permission_choice_action(
            PERM_B,
            "ses_s1",
            "per_claim_b",
            2_000,
        ))
        .expect("perm b");
    store
        .create_pending_action(&permission_choice_action(
            PERM_OTHER,
            "ses_s2",
            "per_claim_other",
            2_000,
        ))
        .expect("perm other");
    let mut busy = pending_action(BUSY, CHAT_ID, ALLOWED_ID, 2_000);
    busy.session_id = Some("ses_s1".to_owned());
    store.create_pending_action(&busy).expect("busy");

    assert!(
        store
            .claim_expired_permission_action(PERM_A, 1_999)
            .expect("not expired")
            .is_none()
    );
    let claimed = store
        .claim_expired_permission_action(PERM_A, 2_000)
        .expect("claim")
        .expect("claimed expired action");
    assert_eq!(claimed.action.key, PERM_A);
    assert_eq!(claimed.action.consumed_at, Some(2_000));
    let sibling_keys: Vec<&str> = claimed
        .siblings
        .iter()
        .map(|sibling| sibling.key.as_str())
        .collect();
    assert_eq!(sibling_keys, [PERM_B]);
    assert_eq!(claimed.siblings[0].consumed_at, Some(2_000));
    assert!(
        store
            .claim_expired_permission_action(PERM_A, 2_000)
            .expect("double claim")
            .is_none()
    );
    assert!(
        store
            .claim_expired_permission_action(PERM_B, 2_000)
            .expect("sibling already claimed")
            .is_none()
    );
    assert_eq!(
        store
            .get_pending_action(PERM_B)
            .expect("get sibling")
            .expect("exists")
            .consumed_at,
        Some(2_000)
    );
    assert_eq!(
        store
            .get_pending_action(PERM_OTHER)
            .expect("get other")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(BUSY)
            .expect("get busy")
            .expect("exists")
            .consumed_at,
        None
    );
    let other_claim = store
        .claim_expired_permission_action(PERM_OTHER, 2_000)
        .expect("claim other")
        .expect("other expired");
    assert!(other_claim.siblings.is_empty());
    // Busy choices are never expired through the permission claim path.
    assert!(
        store
            .claim_expired_permission_action(BUSY, 9_999)
            .expect("busy claim")
            .is_none()
    );
}

const FORM_KEY_1: &str = "11111111111111111111111111111111";
const FORM_KEY_2: &str = "22222222222222222222222222222222";
const FORM_KEY_3: &str = "33333333333333333333333333333333";
const FORM_KEY_4: &str = "44444444444444444444444444444444";

fn form_action(
    key: &str,
    session_id: &str,
    form_id: &str,
    chat_id: i64,
    from_id: u64,
    created_at: i64,
    expires_at: i64,
) -> NewPendingAction {
    NewPendingAction {
        key: key.to_owned(),
        kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
        chat_id,
        from_id,
        session_id: Some(session_id.to_owned()),
        prompt_text: String::new(),
        message_id: None,
        permission: None,
        form_id: Some(form_id.to_owned()),
        attachments: Vec::new(),
        created_at,
        expires_at,
    }
}

fn sample_form(form_id: &str, session_id: &str, expires_at: i64) -> NewPendingForm {
    NewPendingForm {
        form_id: form_id.to_owned(),
        session_id: session_id.to_owned(),
        chat_id: CHAT_ID,
        from_id: ALLOWED_ID,
        title: "Sensitive form title".to_owned(),
        fields: vec![
            PendingFormField {
                key: "q0".to_owned(),
                title: "Sensitive first question".to_owned(),
                description: Some("Sensitive first description".to_owned()),
                kind: "string".to_owned(),
                options: vec![
                    PendingFormOption {
                        value: "Alpha".to_owned(),
                        label: "Alpha label".to_owned(),
                        description: Some("Sensitive option description".to_owned()),
                    },
                    PendingFormOption {
                        value: "Beta".to_owned(),
                        label: "Beta label".to_owned(),
                        description: None,
                    },
                ],
                custom: true,
            },
            PendingFormField {
                key: "q1".to_owned(),
                title: "Sensitive second question".to_owned(),
                description: Some("Second free text prompt".to_owned()),
                kind: "string".to_owned(),
                options: Vec::new(),
                custom: false,
            },
        ],
        created_at: 1_000,
        expires_at,
    }
}

const V5_SCHEMA: &str = r"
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

#[test]
fn migrates_v5_database_in_place_preserving_chat_state_and_rows_and_adds_project_column() {
    const BUSY_KEY: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcd01";
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let conn = Connection::open(&path).expect("create v5 database");
        conn.execute_batch(V3_SCHEMA).expect("apply v3 schema");
        conn.execute_batch(V4_SCHEMA).expect("apply v4 migration");
        conn.execute_batch(V5_SCHEMA).expect("apply v5 migration");
        conn.execute(
            "INSERT INTO chat_state (chat_id, session_id, updated_at)
             VALUES (?1, 'ses_v5_existing', 100)",
            [CHAT_ID],
        )
        .expect("insert chat_state");
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status,
                 received_at, updated_at
             ) VALUES (20, ?1, ?2, 'legacy v5 text', ?3, 'done', 100, 110)",
            params![
                i64::try_from(ALLOWED_ID).expect("id fits"),
                CHAT_ID,
                MESSAGE_DATE
            ],
        )
        .expect("insert inbox");
        conn.execute(
            "INSERT INTO runs (chat_id, session_id, prompt_message_id, status, created_at, updated_at)
             VALUES (?1, 'ses_v5_existing', 'msg_v5', 'done', 100, 110)",
            [CHAT_ID],
        )
        .expect("insert run");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at,
                 expires_at, consumed_at, message_id, permission_request_id,
                 permission_action, permission_resources, permission_save, form_id
             ) VALUES (?1, 'busy_choice', ?2, ?3, 'ses_v5_existing', 'legacy busy prompt',
                       100, 500, NULL, 81, NULL, NULL, NULL, NULL, NULL)",
            params![
                BUSY_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert busy action");
        conn.execute(
            "INSERT INTO pending_forms (
                 form_id, session_id, chat_id, from_id, title, fields_json,
                 current_field, answers_json, status, created_at, expires_at,
                 settled_at, message_id
             ) VALUES ('frm_v5', 'ses_v5_existing', ?1, ?2, 'Legacy form',
                       '[]', 0, '{}', 'active', 100, 500, NULL, NULL)",
            params![CHAT_ID, i64::try_from(ALLOWED_ID).expect("id fits")],
        )
        .expect("insert pending form");
        conn.pragma_update(None, "user_version", 5_i64)
            .expect("set v5 user_version");
    }

    let store = Store::open(&path).expect("migrate v5 to v6");
    assert_eq!(
        store.get_session(CHAT_ID).expect("session preserved"),
        Some("ses_v5_existing".to_owned())
    );
    assert_eq!(
        store.get_project(CHAT_ID).expect("project defaults null"),
        None
    );
    assert_eq!(store.list_all().expect("inbox").len(), 1, "inbox preserved");
    assert_eq!(
        store.list_active_forms().expect("forms").len(),
        1,
        "pending form preserved"
    );
    let busy = store
        .get_pending_action(BUSY_KEY)
        .expect("action lookup")
        .expect("pending action preserved");
    assert_eq!(busy.prompt_text, "legacy busy prompt");
    assert_eq!(
        store
            .list_all()
            .expect("inbox")
            .first()
            .and_then(|entry| entry.text.as_deref()),
        Some("legacy v5 text")
    );

    store
        .set_project(CHAT_ID, "ghostlink")
        .expect("project column usable after migration");
    assert_eq!(
        store.get_project(CHAT_ID).expect("project stored"),
        Some("ghostlink".to_owned())
    );
    assert_eq!(
        store.get_session(CHAT_ID).expect("session still preserved"),
        Some("ses_v5_existing".to_owned())
    );
    drop(store);

    let store = Store::open(&path).expect("reopen migrated database");
    assert_eq!(
        store.get_project(CHAT_ID).expect("project persisted"),
        Some("ghostlink".to_owned())
    );
    assert_eq!(
        store.get_session(CHAT_ID).expect("session persisted"),
        Some("ses_v5_existing".to_owned())
    );
    drop(store);

    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(chat_state)")
        .expect("prepare table_info")
        .query_map([], |row| row.get::<_, String>(1))
        .expect("query table_info")
        .collect::<Result<_, _>>()
        .expect("collect columns");
    assert_eq!(
        columns,
        ["chat_id", "session_id", "updated_at", "project_name"]
    );
}

#[test]
fn migrates_v4_database_in_place_preserving_permission_rows_and_adds_form_schema() {
    const BUSY_KEY: &str = "ababababababababababababababab01";
    const PERM_KEY: &str = "ababababababababababababababab02";
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let conn = Connection::open(&path).expect("create v4 database");
        conn.execute_batch(V3_SCHEMA).expect("apply v3 schema");
        conn.execute_batch(V4_SCHEMA).expect("apply v4 migration");
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status,
                 received_at, updated_at
             ) VALUES (10, ?1, ?2, 'legacy v4 text', ?3, 'done', 100, 110)",
            params![
                i64::try_from(ALLOWED_ID).expect("id fits"),
                CHAT_ID,
                MESSAGE_DATE
            ],
        )
        .expect("insert inbox");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at,
                 expires_at, consumed_at, message_id, permission_request_id,
                 permission_action, permission_resources, permission_save
             ) VALUES (?1, 'busy_choice', ?2, ?3, 'ses_v4', 'legacy busy prompt',
                       100, 500, NULL, 71, NULL, NULL, NULL, NULL)",
            params![
                BUSY_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert busy action");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at,
                 expires_at, consumed_at, message_id, permission_request_id,
                 permission_action, permission_resources, permission_save
             ) VALUES (?1, 'permission_choice', ?2, ?3, 'ses_v4', '',
                       100, 500, NULL, 72, 'per_v4', 'shell',
                       '[\"ls\"]', '[\"ls *\"]')",
            params![
                PERM_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert permission action");
        conn.execute(
            "INSERT INTO queued_prompts (
                 chat_id, session_id, prompt_text, prompt_message_id, priority, created_at
             ) VALUES (?1, 'ses_v4', 'legacy queued', 'msg_q_v4', 1, 120)",
            [CHAT_ID],
        )
        .expect("insert queued prompt");
        conn.pragma_update(None, "user_version", 4_i64)
            .expect("set v4 user_version");
    }

    let store = Store::open(&path).expect("migrate v4 to v5");
    let busy = store
        .get_pending_action(BUSY_KEY)
        .expect("busy lookup")
        .expect("busy preserved");
    assert_eq!(busy.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(busy.prompt_text, "legacy busy prompt");
    assert_eq!(busy.message_id, Some(71));
    assert_eq!(busy.form_id, None);
    let permission = store
        .get_pending_action(PERM_KEY)
        .expect("permission lookup")
        .expect("permission preserved");
    assert_eq!(permission.kind, PENDING_ACTION_KIND_PERMISSION_CHOICE);
    assert_eq!(permission.message_id, Some(72));
    assert_eq!(permission.form_id, None);
    let permission_context = permission.permission.expect("permission context preserved");
    assert_eq!(permission_context.request_id, "per_v4");
    assert_eq!(permission_context.resources, ["ls"]);
    assert_eq!(permission_context.save, ["ls *"]);
    assert_eq!(
        store
            .list_all()
            .expect("inbox")
            .iter()
            .map(|entry| entry.text.as_deref())
            .collect::<Vec<_>>(),
        [Some("legacy v4 text")]
    );
    assert_eq!(store.queued_prompt_count("ses_v4").expect("count"), 1);
    assert_eq!(
        store
            .list_unconsumed_permission_actions()
            .expect("permissions")
            .len(),
        1
    );

    let form = store
        .create_pending_form(&sample_form("frm_v5", "ses_v4", 2_000))
        .expect("create form on migrated schema");
    assert_eq!(form.status, FormStatus::Active);
    store
        .create_pending_action(&form_action(
            FORM_KEY_1, "ses_v4", "frm_v5", CHAT_ID, ALLOWED_ID, 1_000, 2_000,
        ))
        .expect("create form action on migrated schema");
    assert_eq!(
        store
            .list_unconsumed_form_actions()
            .expect("form actions")
            .len(),
        1
    );

    drop(store);
    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'index' AND name NOT LIKE 'sqlite_%'
             ORDER BY name",
        )
        .expect("prepare index list");
    let indexes: Vec<String> = statement
        .query_map([], |row| row.get(0))
        .expect("query index list")
        .collect::<Result<_, _>>()
        .expect("collect indexes");
    for name in [
        "pending_actions_one_active_form",
        "pending_actions_form_id",
        "pending_forms_session",
        "pending_forms_expires_at",
        "pending_actions_one_active_permission",
    ] {
        assert!(indexes.contains(&name.to_owned()), "missing index {name}");
    }
}

#[test]
fn form_pending_state_round_trips_redacts_and_enforces_validation_and_duplicates() {
    let store = Store::open_in_memory().expect("open store");
    let form = store
        .create_pending_form(&sample_form("frm_1", "ses_a", 2_000))
        .expect("create form");
    assert_eq!(form.form_id, "frm_1");
    assert_eq!(form.status, FormStatus::Active);
    assert_eq!(form.current_field, 0);
    assert!(form.answers.is_empty());
    assert_eq!(form.fields.len(), 2);
    assert_eq!(form.fields[0].options[0].value, "Alpha");

    assert!(matches!(
        store.create_pending_form(&sample_form("frm_1", "ses_a", 2_000)),
        Err(StoreError::PendingFormExists)
    ));
    for invalid in [
        {
            let mut form = sample_form("frm_blank_id", "ses_a", 2_000);
            form.form_id = "  ".to_owned();
            form
        },
        {
            let mut form = sample_form("frm_blank_session", "  ", 2_000);
            form.session_id = "  ".to_owned();
            form
        },
        {
            let mut form = sample_form("frm_blank_key", "ses_a", 2_000);
            form.fields[0].key = "  ".to_owned();
            form
        },
        {
            let mut form = sample_form("frm_dup_key", "ses_a", 2_000);
            form.fields[1].key = "q0".to_owned();
            form
        },
    ] {
        assert!(
            matches!(
                store.create_pending_form(&invalid),
                Err(StoreError::InvalidInput(_))
            ),
            "expected invalid input for {}",
            invalid.form_id
        );
    }
    assert!(matches!(
        store.get_pending_form("   "),
        Err(StoreError::InvalidInput(_))
    ));
    assert_eq!(store.get_pending_form("missing").expect("missing"), None);

    let loaded = store
        .get_pending_form("frm_1")
        .expect("load")
        .expect("exists");
    assert_eq!(loaded, form);
    let debug = format!("{loaded:?}");
    assert!(debug.contains("[REDACTED]"), "{debug}");
    for secret in [
        "Sensitive form title",
        "Sensitive first question",
        "Sensitive first description",
        "Alpha label",
        "Sensitive option description",
        "Second free text prompt",
    ] {
        assert!(!debug.contains(secret), "leaked {secret}: {debug}");
    }
    let new_form_debug = format!("{:?}", sample_form("frm_1", "ses_a", 2_000));
    assert!(!new_form_debug.contains("Sensitive form title"));
    let field_debug = format!("{:?}", form.fields[0]);
    assert!(!field_debug.contains("Sensitive first question"));
    assert!(!field_debug.contains("Sensitive option description"));
    let option_debug = format!("{:?}", form.fields[0].options[0]);
    assert!(!option_debug.contains("Alpha label"));
    assert!(!option_debug.contains("Alpha"));

    // Form pending actions require form context and form kind, and reject
    // conflicting permission/prompt fields.
    assert!(is_form_action_kind(PENDING_ACTION_KIND_FORM_CHOICE));
    assert!(!is_form_action_kind(PENDING_ACTION_KIND_BUSY_CHOICE));
    let mut missing_form = form_action(
        FORM_KEY_1, "ses_a", "frm_1", CHAT_ID, ALLOWED_ID, 1_000, 2_000,
    );
    missing_form.form_id = None;
    assert!(matches!(
        store.create_pending_action(&missing_form),
        Err(StoreError::InvalidInput(_))
    ));
    let mut with_permission = form_action(
        FORM_KEY_1, "ses_a", "frm_1", CHAT_ID, ALLOWED_ID, 1_000, 2_000,
    );
    with_permission.permission = Some(PendingPermission {
        request_id: "per".to_owned(),
        action: "shell".to_owned(),
        resources: vec!["ls".to_owned()],
        save: vec!["ls *".to_owned()],
    });
    assert!(matches!(
        store.create_pending_action(&with_permission),
        Err(StoreError::InvalidInput(_))
    ));
    let mut with_prompt = form_action(
        FORM_KEY_1, "ses_a", "frm_1", CHAT_ID, ALLOWED_ID, 1_000, 2_000,
    );
    with_prompt.prompt_text = "not allowed".to_owned();
    assert!(matches!(
        store.create_pending_action(&with_prompt),
        Err(StoreError::InvalidInput(_))
    ));
    let mut busy_with_form = pending_action(FORM_KEY_1, CHAT_ID, ALLOWED_ID, 2_000);
    busy_with_form.form_id = Some("frm_1".to_owned());
    assert!(matches!(
        store.create_pending_action(&busy_with_form),
        Err(StoreError::InvalidInput(_))
    ));
    let mut permission_with_form = permission_choice_action(FORM_KEY_1, "ses_a", "per_1", 2_000);
    permission_with_form.form_id = Some("frm_1".to_owned());
    assert!(matches!(
        store.create_pending_action(&permission_with_form),
        Err(StoreError::InvalidInput(_))
    ));

    let action = store
        .create_pending_action(&form_action(
            FORM_KEY_1, "ses_a", "frm_1", CHAT_ID, ALLOWED_ID, 1_000, 2_000,
        ))
        .expect("create form action");
    assert_eq!(action.form_id.as_deref(), Some("frm_1"));
    assert_eq!(action.prompt_text, "");
    assert_eq!(action.message_id, None);
    let action_debug = format!("{action:?}");
    assert!(!action_debug.contains(FORM_KEY_1), "{action_debug}");
    assert!(action_debug.contains("[REDACTED]"));
    assert!(
        store
            .set_pending_action_message_id(FORM_KEY_1, 88)
            .expect("set message id")
    );
    assert_eq!(
        store
            .active_form_action("frm_1")
            .expect("active form action")
            .expect("exists")
            .message_id,
        Some(88)
    );
    // One active form action per form ID.
    assert!(matches!(
        store.create_pending_action(&form_action(
            FORM_KEY_2, "ses_a", "frm_1", CHAT_ID, ALLOWED_ID, 1_001, 2_000,
        )),
        Err(StoreError::PendingActionExists)
    ));
    assert_eq!(store.list_active_forms().expect("list active").len(), 1);
    assert_eq!(store.list_unconsumed_form_actions().expect("list").len(), 1);
}

#[test]
fn form_option_answers_advance_accumulate_submit_once_and_enforce_binding() {
    let store = Store::open_in_memory().expect("open store");
    let form = sample_form("frm_opt", "ses_opt", 2_000);
    store.create_pending_form(&form).expect("create form");
    // Replace the second field with an option-only field for this test.
    store
        .create_pending_form(&NewPendingForm {
            fields: vec![
                form.fields[0].clone(),
                PendingFormField {
                    key: "q1".to_owned(),
                    title: "Second option".to_owned(),
                    description: None,
                    kind: "string".to_owned(),
                    options: vec![
                        PendingFormOption {
                            value: "Gamma".to_owned(),
                            label: "Gamma".to_owned(),
                            description: None,
                        },
                        PendingFormOption {
                            value: "Delta".to_owned(),
                            label: "Delta".to_owned(),
                            description: None,
                        },
                    ],
                    custom: false,
                },
            ],
            ..form
        })
        .expect_err("duplicate form id");

    let store = Store::open_in_memory().expect("fresh store");
    let mut new_form = sample_form("frm_opt", "ses_opt", 2_000);
    new_form.fields[1] = PendingFormField {
        key: "q1".to_owned(),
        title: "Second option".to_owned(),
        description: None,
        kind: "string".to_owned(),
        options: vec![
            PendingFormOption {
                value: "Gamma".to_owned(),
                label: "Gamma".to_owned(),
                description: None,
            },
            PendingFormOption {
                value: "Delta".to_owned(),
                label: "Delta".to_owned(),
                description: None,
            },
        ],
        custom: false,
    };
    store.create_pending_form(&new_form).expect("create form");
    store
        .create_pending_action(&form_action(
            FORM_KEY_1, "ses_opt", "frm_opt", CHAT_ID, ALLOWED_ID, 1_000, 2_000,
        ))
        .expect("first action");
    store
        .create_pending_action(&pending_action(
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaab001",
            CHAT_ID,
            ALLOWED_ID,
            2_000,
        ))
        .expect("busy action");

    // Wrong kind, wrong user/chat, bad option index, and expiry never consume.
    assert_eq!(
        store
            .answer_form_option_by_key(
                "aaaaaaaaaaaaaaaaaaaaaaaaaaaab001",
                ALLOWED_ID,
                CHAT_ID,
                0,
                FORM_KEY_2,
                2_500,
                1_500,
            )
            .expect("wrong kind"),
        FormOptionOutcome::Unavailable
    );
    assert_eq!(
        store
            .get_pending_action("aaaaaaaaaaaaaaaaaaaaaaaaaaaab001")
            .expect("busy")
            .expect("exists")
            .consumed_at,
        None
    );
    for (from_id, chat_id) in [(ALLOWED_ID + 1, CHAT_ID), (ALLOWED_ID, CHAT_ID + 1)] {
        assert_eq!(
            store
                .answer_form_option_by_key(
                    FORM_KEY_1, from_id, chat_id, 0, FORM_KEY_2, 2_500, 1_500,
                )
                .expect("wrong binding"),
            FormOptionOutcome::Unavailable
        );
    }
    assert_eq!(
        store
            .answer_form_option_by_key(
                FORM_KEY_1, ALLOWED_ID, CHAT_ID, 99, FORM_KEY_2, 2_500, 1_500,
            )
            .expect("bad index"),
        FormOptionOutcome::Unavailable
    );
    assert_eq!(
        store
            .answer_form_option_by_key(
                FORM_KEY_1,
                ALLOWED_ID,
                CHAT_ID,
                0,
                FORM_KEY_2,
                2_500,
                2_000,
            )
            .expect("expired"),
        FormOptionOutcome::Expired
    );
    assert_eq!(
        store
            .get_pending_action(FORM_KEY_1)
            .expect("action")
            .expect("exists")
            .consumed_at,
        None
    );

    let advanced = store
        .answer_form_option_by_key(FORM_KEY_1, ALLOWED_ID, CHAT_ID, 1, FORM_KEY_2, 2_500, 1_500)
        .expect("answer first field");
    match advanced {
        FormOptionOutcome::Advanced {
            form,
            consumed_actions,
            next_action_key,
        } => {
            assert_eq!(form.current_field, 1);
            assert_eq!(form.answers.get("q0"), Some(&serde_json::json!("Beta")));
            assert_eq!(form.expires_at, 2_500);
            assert_eq!(consumed_actions.len(), 1);
            assert_eq!(consumed_actions[0].key, FORM_KEY_1);
            assert_eq!(consumed_actions[0].consumed_at, Some(1_500));
            assert_eq!(next_action_key, FORM_KEY_2);
            let debug = format!("{form:?}");
            assert!(!debug.contains("Beta"), "{debug}");
            assert!(!debug.contains("secret"), "{debug}");
        }
        other => panic!("expected advanced, got {other:?}"),
    }
    assert!(matches!(
        store
            .answer_form_option_by_key(
                FORM_KEY_1,
                ALLOWED_ID,
                CHAT_ID,
                0,
                FORM_KEY_3,
                2_600,
                1_600,
            )
            .expect("double click"),
        FormOptionOutcome::Unavailable
    ));
    let next_action = store
        .get_pending_action(FORM_KEY_2)
        .expect("next action")
        .expect("exists");
    assert_eq!(next_action.kind, PENDING_ACTION_KIND_FORM_CHOICE);
    assert_eq!(next_action.form_id.as_deref(), Some("frm_opt"));
    assert_eq!(next_action.expires_at, 2_500);
    assert_eq!(
        store
            .active_form_action("frm_opt")
            .expect("active")
            .expect("exists")
            .key,
        FORM_KEY_2
    );
    let persisted = store
        .get_pending_form("frm_opt")
        .expect("form")
        .expect("exists");
    assert_eq!(persisted.current_field, 1);
    assert_eq!(
        persisted.answers.get("q0"),
        Some(&serde_json::json!("Beta"))
    );

    let submitted = store
        .answer_form_option_by_key(FORM_KEY_2, ALLOWED_ID, CHAT_ID, 0, FORM_KEY_3, 2_600, 1_600)
        .expect("submit");
    match submitted {
        FormOptionOutcome::Submit {
            form,
            consumed_actions,
        } => {
            assert_eq!(form.status, FormStatus::Submitting);
            assert_eq!(form.answers.len(), 2);
            assert_eq!(form.answers.get("q0"), Some(&serde_json::json!("Beta")));
            assert_eq!(form.answers.get("q1"), Some(&serde_json::json!("Gamma")));
            assert_eq!(consumed_actions.len(), 1);
            assert_eq!(consumed_actions[0].key, FORM_KEY_2);
            assert_eq!(consumed_actions[0].consumed_at, Some(1_600));
        }
        other => panic!("expected submit, got {other:?}"),
    }
    let stored = store
        .get_pending_form("frm_opt")
        .expect("form")
        .expect("exists");
    assert_eq!(stored.status, FormStatus::Submitting);
    assert_eq!(stored.title, "");
    assert!(stored.fields.is_empty());
    assert!(stored.answers.is_empty());
    assert_eq!(stored.settled_at, None);
    assert!(store.list_active_forms().expect("active").is_empty());
    assert_eq!(store.list_submitting_forms().expect("submitting").len(), 1);
    assert!(
        store
            .list_unconsumed_form_actions()
            .expect("active form actions")
            .is_empty()
    );
    assert_eq!(
        store
            .answer_form_option_by_key(
                FORM_KEY_2,
                ALLOWED_ID,
                CHAT_ID,
                0,
                FORM_KEY_3,
                2_600,
                1_700,
            )
            .expect("double submit"),
        FormOptionOutcome::Unavailable
    );
    let finalized = store
        .finalize_pending_form("frm_opt", true, 1_700)
        .expect("finalize")
        .expect("transitioned");
    assert_eq!(finalized.forms.len(), 1);
    assert_eq!(finalized.forms[0].status, FormStatus::Settled);
    assert_eq!(finalized.forms[0].settled_at, Some(1_700));
    assert!(finalized.actions.is_empty());
    assert!(
        store
            .finalize_pending_form("frm_opt", true, 1_800)
            .expect("duplicate finalize")
            .is_none()
    );
    assert_eq!(
        store
            .get_pending_form("frm_opt")
            .expect("form")
            .expect("exists")
            .status,
        FormStatus::Settled
    );
    assert_eq!(
        store
            .get_pending_action("aaaaaaaaaaaaaaaaaaaaaaaaaaaab001")
            .expect("busy")
            .expect("exists")
            .consumed_at,
        None
    );
    assert!(matches!(
        store.create_pending_form(&new_form),
        Err(StoreError::PendingFormExists)
    ));
}

#[test]
fn form_text_answers_validate_binding_allow_free_text_and_submit_once() {
    let store = Store::open_in_memory().expect("open store");
    let new_form = NewPendingForm {
        form_id: "frm_text".to_owned(),
        session_id: "ses_text".to_owned(),
        chat_id: CHAT_ID,
        from_id: ALLOWED_ID,
        title: "Mixed form".to_owned(),
        fields: vec![
            PendingFormField {
                key: "q0".to_owned(),
                title: "Custom with options".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: true,
            },
            PendingFormField {
                key: "q1".to_owned(),
                title: "Empty options free text".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: Vec::new(),
                custom: false,
            },
            PendingFormField {
                key: "q2".to_owned(),
                title: "Option only".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Gamma".to_owned(),
                    label: "Gamma".to_owned(),
                    description: None,
                }],
                custom: false,
            },
        ],
        created_at: 1_000,
        expires_at: 2_000,
    };
    store.create_pending_form(&new_form).expect("create form");
    store
        .create_pending_action(&form_action(
            FORM_KEY_1, "ses_text", "frm_text", CHAT_ID, ALLOWED_ID, 1_000, 2_000,
        ))
        .expect("action");
    for (session_id, chat_id, from_id) in [
        ("ses_other", CHAT_ID, ALLOWED_ID),
        ("ses_text", CHAT_ID + 1, ALLOWED_ID),
        ("ses_text", CHAT_ID, ALLOWED_ID + 1),
    ] {
        assert_eq!(
            store
                .answer_form_text(
                    session_id,
                    chat_id,
                    from_id,
                    "not routed",
                    FORM_KEY_2,
                    2_500,
                    1_500,
                )
                .expect("wrong binding"),
            FormTextOutcome::NoActiveForm
        );
    }
    match store
        .answer_form_text(
            "ses_text",
            CHAT_ID,
            ALLOWED_ID,
            "secret custom answer",
            FORM_KEY_2,
            2_500,
            1_500,
        )
        .expect("text first field")
    {
        FormTextOutcome::Advanced {
            form,
            consumed_actions,
            next_action_key,
        } => {
            assert_eq!(form.current_field, 1);
            assert_eq!(form.expires_at, 2_500);
            assert_eq!(
                form.answers.get("q0"),
                Some(&serde_json::json!("secret custom answer"))
            );
            assert_eq!(consumed_actions.len(), 1);
            assert_eq!(consumed_actions[0].key, FORM_KEY_1);
            assert_eq!(consumed_actions[0].consumed_at, Some(1_500));
            assert_eq!(next_action_key, FORM_KEY_2);
            let debug = format!("{form:?}");
            assert!(!debug.contains("secret custom answer"), "{debug}");
        }
        other => panic!("expected advanced, got {other:?}"),
    }
    assert_eq!(
        store
            .active_form_action("frm_text")
            .expect("active")
            .expect("exists")
            .key,
        FORM_KEY_2
    );
    match store
        .answer_form_text(
            "ses_text",
            CHAT_ID,
            ALLOWED_ID,
            "empty options answer",
            FORM_KEY_3,
            2_600,
            1_600,
        )
        .expect("text second field")
    {
        FormTextOutcome::Advanced {
            form,
            consumed_actions,
            next_action_key,
        } => {
            assert_eq!(form.current_field, 2);
            assert_eq!(
                form.answers.get("q1"),
                Some(&serde_json::json!("empty options answer"))
            );
            assert_eq!(consumed_actions[0].key, FORM_KEY_2);
            assert_eq!(next_action_key, FORM_KEY_3);
        }
        other => panic!("expected advanced second field, got {other:?}"),
    }
    assert_eq!(
        store
            .answer_form_text(
                "ses_text",
                CHAT_ID,
                ALLOWED_ID,
                "text on option-only field",
                FORM_KEY_4,
                2_700,
                1_700,
            )
            .expect("option-only reminder"),
        FormTextOutcome::OptionOnly {
            form_id: "frm_text".to_owned()
        }
    );
    assert_eq!(
        store
            .get_pending_action(FORM_KEY_3)
            .expect("action")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_form("frm_text")
            .expect("form")
            .expect("exists")
            .current_field,
        2
    );
    match store
        .answer_form_option_by_key(FORM_KEY_3, ALLOWED_ID, CHAT_ID, 0, FORM_KEY_4, 2_700, 1_700)
        .expect("final option")
    {
        FormOptionOutcome::Submit {
            form,
            consumed_actions,
        } => {
            assert_eq!(form.status, FormStatus::Submitting);
            assert_eq!(
                form.answers.get("q0"),
                Some(&serde_json::json!("secret custom answer"))
            );
            assert_eq!(
                form.answers.get("q1"),
                Some(&serde_json::json!("empty options answer"))
            );
            assert_eq!(form.answers.get("q2"), Some(&serde_json::json!("Gamma")));
            assert_eq!(consumed_actions[0].key, FORM_KEY_3);
        }
        other => panic!("expected submit, got {other:?}"),
    }
    let stored = store
        .get_pending_form("frm_text")
        .expect("form")
        .expect("exists");
    assert_eq!(stored.status, FormStatus::Submitting);
    assert_eq!(stored.title, "");
    assert!(stored.fields.is_empty());
    assert!(stored.answers.is_empty());
    let finalized = store
        .finalize_pending_form("frm_text", false, 1_800)
        .expect("finalize failure")
        .expect("transitioned");
    assert_eq!(finalized.forms[0].status, FormStatus::Cancelled);
    assert_eq!(
        store
            .get_pending_form("frm_text")
            .expect("form")
            .expect("exists")
            .status,
        FormStatus::Cancelled
    );

    // Expired forms report Expired without mutating state.
    let expired_form = sample_form("frm_expired_text", "ses_expired_text", 2_000);
    store
        .create_pending_form(&expired_form)
        .expect("expired form");
    store
        .create_pending_action(&form_action(
            FORM_KEY_4,
            "ses_expired_text",
            "frm_expired_text",
            CHAT_ID,
            ALLOWED_ID,
            1_000,
            2_000,
        ))
        .expect("expired action");
    assert_eq!(
        store
            .answer_form_text(
                "ses_expired_text",
                CHAT_ID,
                ALLOWED_ID,
                "too late",
                "55555555555555555555555555555555",
                3_000,
                2_000,
            )
            .expect("expired text"),
        FormTextOutcome::Expired {
            form_id: "frm_expired_text".to_owned(),
            session_id: "ses_expired_text".to_owned(),
        }
    );
    assert_eq!(
        store
            .get_pending_action(FORM_KEY_4)
            .expect("expired action")
            .expect("exists")
            .consumed_at,
        None
    );
}

#[test]
fn form_cancel_expiry_and_key_claims_are_atomic_and_isolate_other_actions() {
    let store = Store::open_in_memory().expect("open store");
    let busy_key = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbb01";
    let perm_key = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbb02";
    store
        .create_pending_action(&pending_action(busy_key, CHAT_ID, ALLOWED_ID, 9_999))
        .expect("busy");
    store
        .create_pending_action(&permission_choice_action(
            perm_key,
            "ses_cancel",
            "per_keep",
            9_999,
        ))
        .expect("permission");

    store
        .create_pending_form(&sample_form("frm_cancel", "ses_cancel", 2_000))
        .expect("form cancel");
    store
        .create_pending_action(&form_action(
            FORM_KEY_1,
            "ses_cancel",
            "frm_cancel",
            CHAT_ID,
            ALLOWED_ID,
            1_000,
            2_000,
        ))
        .expect("action cancel");
    store
        .set_pending_action_message_id(FORM_KEY_1, 601)
        .expect("message id");

    assert_eq!(
        store
            .cancel_pending_form_by_key(FORM_KEY_1, ALLOWED_ID + 1, CHAT_ID, 1_500)
            .expect("wrong user"),
        FormCancelOutcome::Unavailable
    );
    assert_eq!(
        store
            .cancel_pending_form_by_key(busy_key, ALLOWED_ID, CHAT_ID, 1_500)
            .expect("wrong kind"),
        FormCancelOutcome::Unavailable
    );
    assert_eq!(
        store
            .cancel_pending_form_by_key(FORM_KEY_1, ALLOWED_ID, CHAT_ID, 2_000)
            .expect("expired cancel"),
        FormCancelOutcome::Expired
    );
    assert_eq!(
        store
            .get_pending_action(FORM_KEY_1)
            .expect("action")
            .expect("exists")
            .consumed_at,
        None
    );
    let claimed = match store
        .cancel_pending_form_by_key(FORM_KEY_1, ALLOWED_ID, CHAT_ID, 1_500)
        .expect("cancel")
    {
        FormCancelOutcome::Claimed(claimed) => claimed,
        other => panic!("expected claimed, got {other:?}"),
    };
    assert_eq!(claimed.form.status, FormStatus::Cancelled);
    assert_eq!(claimed.form.settled_at, Some(1_500));
    assert_eq!(claimed.form.title, "");
    assert!(claimed.form.fields.is_empty());
    assert!(claimed.form.answers.is_empty());
    assert_eq!(claimed.actions.len(), 1);
    assert_eq!(claimed.actions[0].key, FORM_KEY_1);
    assert_eq!(claimed.actions[0].message_id, Some(601));
    assert_eq!(claimed.actions[0].consumed_at, Some(1_500));
    let stored = store
        .get_pending_form("frm_cancel")
        .expect("form")
        .expect("exists");
    assert_eq!(stored.status, FormStatus::Cancelled);
    assert_eq!(stored.title, "");
    assert!(matches!(
        store.cancel_pending_form_by_key(FORM_KEY_1, ALLOWED_ID, CHAT_ID, 1_600),
        Ok(FormCancelOutcome::Unavailable)
    ));
    assert!(
        store
            .claim_expired_form_action(FORM_KEY_1, 9_999)
            .expect("expired after cancel")
            .is_none()
    );

    // Expired action claim works once at the TTL boundary.
    store
        .create_pending_form(&sample_form("frm_expire", "ses_cancel", 2_000))
        .expect("form expire");
    store
        .create_pending_action(&form_action(
            FORM_KEY_2,
            "ses_cancel",
            "frm_expire",
            CHAT_ID,
            ALLOWED_ID,
            1_000,
            2_000,
        ))
        .expect("action expire");
    store
        .set_pending_action_message_id(FORM_KEY_2, 602)
        .expect("message id expire");
    assert!(
        store
            .claim_expired_form_action(FORM_KEY_2, 1_999)
            .expect("not yet expired")
            .is_none()
    );
    let expired = store
        .claim_expired_form_action(FORM_KEY_2, 2_000)
        .expect("claim expired")
        .expect("claimed");
    assert_eq!(expired.form.status, FormStatus::Cancelled);
    assert_eq!(expired.form.settled_at, Some(2_000));
    assert_eq!(expired.actions.len(), 1);
    assert_eq!(expired.actions[0].key, FORM_KEY_2);
    assert_eq!(expired.actions[0].message_id, Some(602));
    assert!(
        store
            .claim_expired_form_action(FORM_KEY_2, 2_000)
            .expect("second claim")
            .is_none()
    );
    assert_eq!(
        store
            .get_pending_action(FORM_KEY_2)
            .expect("action")
            .expect("exists")
            .consumed_at,
        Some(2_000)
    );

    // Expired form claim by ID handles forms with no action row.
    store
        .create_pending_form(&sample_form("frm_expire_id", "ses_cancel", 2_000))
        .expect("form expire by id");
    assert!(
        store
            .claim_expired_form("frm_expire_id", 1_999)
            .expect("not expired")
            .is_none()
    );
    let expired_by_id = store
        .claim_expired_form("frm_expire_id", 2_000)
        .expect("claim by id")
        .expect("claimed");
    assert_eq!(expired_by_id.form.status, FormStatus::Cancelled);
    assert!(expired_by_id.actions.is_empty());
    assert!(
        store
            .claim_expired_form("frm_expire_id", 2_001)
            .expect("second claim by id")
            .is_none()
    );

    // Fail-safe claim by form ID works once and consumes its action.
    store
        .create_pending_form(&sample_form("frm_failsafe", "ses_cancel", 3_000))
        .expect("form failsafe");
    store
        .create_pending_action(&form_action(
            FORM_KEY_3,
            "ses_cancel",
            "frm_failsafe",
            CHAT_ID,
            ALLOWED_ID,
            1_000,
            3_000,
        ))
        .expect("action failsafe");
    let claimed = store
        .claim_pending_form_for_cancel("frm_failsafe", 1_500)
        .expect("claim failsafe")
        .expect("claimed");
    assert_eq!(claimed.form.status, FormStatus::Cancelled);
    assert_eq!(claimed.actions.len(), 1);
    assert_eq!(claimed.actions[0].key, FORM_KEY_3);
    assert!(
        store
            .claim_pending_form_for_cancel("frm_failsafe", 1_600)
            .expect("second failsafe")
            .is_none()
    );

    // Busy and permission actions were never touched.
    assert_eq!(
        store
            .get_pending_action(busy_key)
            .expect("busy")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(perm_key)
            .expect("permission")
            .expect("exists")
            .consumed_at,
        None
    );
    assert!(
        store
            .list_unconsumed_form_actions()
            .expect("remaining form actions")
            .is_empty()
    );
}

#[test]
fn form_event_and_session_invalidation_clear_only_form_state() {
    let store = Store::open_in_memory().expect("open store");
    let busy_s1 = "cccccccccccccccccccccccccccccc01";
    let perm_s1 = "cccccccccccccccccccccccccccccc02";
    store
        .create_pending_action(&{
            let mut action = pending_action(busy_s1, CHAT_ID, ALLOWED_ID, 9_999);
            action.session_id = Some("ses_s1".to_owned());
            action
        })
        .expect("busy s1");
    store
        .create_pending_action(&permission_choice_action(
            perm_s1, "ses_s1", "per_keep", 9_999,
        ))
        .expect("perm s1");
    store
        .enqueue_prompt(&queued_prompt("ses_s1", "msg_q", "keep queued", 0, 100))
        .expect("queue");
    for (form_id, key, session) in [
        ("frm_event", FORM_KEY_1, "ses_s1"),
        ("frm_session", FORM_KEY_2, "ses_s2"),
    ] {
        store
            .create_pending_form(&sample_form(form_id, session, 3_000))
            .expect("form");
        store
            .create_pending_action(&form_action(
                key, session, form_id, CHAT_ID, ALLOWED_ID, 1_000, 3_000,
            ))
            .expect("form action");
    }

    assert!(
        store
            .invalidate_pending_form_for_event("frm_event", "ses_wrong", true, 1_500)
            .expect("wrong session")
            .is_none()
    );
    assert_eq!(
        store
            .get_pending_form("frm_event")
            .expect("form")
            .expect("exists")
            .status,
        FormStatus::Active
    );
    let event = store
        .invalidate_pending_form_for_event("frm_event", "ses_s1", true, 1_500)
        .expect("event invalidate")
        .expect("changed");
    assert_eq!(event.forms.len(), 1);
    assert_eq!(event.forms[0].status, FormStatus::Settled);
    assert_eq!(event.actions.len(), 1);
    assert_eq!(event.actions[0].key, FORM_KEY_1);
    assert_eq!(event.actions[0].consumed_at, Some(1_500));
    assert!(
        store
            .invalidate_pending_form_for_event("frm_event", "ses_s1", true, 1_600)
            .expect("duplicate event")
            .is_none()
    );
    assert!(
        store
            .invalidate_pending_form_for_event("frm_missing", "ses_s1", false, 1_600)
            .expect("unknown event")
            .is_none()
    );

    // Session invalidation clears active/submitting forms and all unconsumed
    // form actions in that session only.
    store
        .create_pending_form(&sample_form("frm_s1_c", "ses_s1", 3_000))
        .expect("form s1 c");
    store
        .create_pending_action(&form_action(
            FORM_KEY_3, "ses_s1", "frm_s1_c", CHAT_ID, ALLOWED_ID, 1_000, 3_000,
        ))
        .expect("form action s1 c");
    store
        .set_pending_action_message_id(FORM_KEY_3, 703)
        .expect("message id c");
    let invalidation = store
        .invalidate_pending_forms_for_session("ses_s1", 2_000)
        .expect("session invalidate");
    assert_eq!(invalidation.forms.len(), 1);
    assert_eq!(invalidation.forms[0].form_id, "frm_s1_c");
    assert_eq!(invalidation.forms[0].status, FormStatus::Cancelled);
    assert_eq!(invalidation.actions.len(), 1);
    assert_eq!(invalidation.actions[0].key, FORM_KEY_3);
    assert_eq!(invalidation.actions[0].message_id, Some(703));
    let second = store
        .invalidate_pending_forms_for_session("ses_s1", 2_100)
        .expect("second session invalidate");
    assert!(second.forms.is_empty());
    assert!(second.actions.is_empty());
    assert_eq!(
        store
            .get_pending_form("frm_session")
            .expect("other session form")
            .expect("exists")
            .status,
        FormStatus::Active
    );
    assert_eq!(
        store
            .get_pending_action(FORM_KEY_2)
            .expect("other session action")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(busy_s1)
            .expect("busy")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(perm_s1)
            .expect("permission")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(store.queued_prompt_count("ses_s1").expect("queue"), 1);
    assert!(matches!(
        store.invalidate_pending_forms_for_session("  ", 2_000),
        Err(StoreError::InvalidInput(_))
    ));
}

#[test]
fn migrates_v6_database_in_place_preserving_all_rows_and_adds_outbox_table() {
    const BUSY_KEY: &str = "efefefefefefefefefefefefefefef01";
    const FORM_KEY: &str = "efefefefefefefefefefefefefefef02";
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let conn = Connection::open(&path).expect("create v6 database");
        conn.execute_batch(V3_SCHEMA).expect("apply v3 schema");
        conn.execute_batch(V4_SCHEMA).expect("apply v4 migration");
        conn.execute_batch(V5_SCHEMA).expect("apply v5 migration");
        conn.execute_batch("ALTER TABLE chat_state ADD COLUMN project_name TEXT NULL;")
            .expect("apply v6 migration");
        conn.execute(
            "INSERT INTO chat_state (chat_id, session_id, project_name, updated_at)
             VALUES (?1, 'ses_v6_existing', 'ghostlink', 100)",
            [CHAT_ID],
        )
        .expect("insert chat_state");
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status,
                 received_at, updated_at
             ) VALUES (30, ?1, ?2, 'legacy v6 text', ?3, 'done', 100, 110)",
            params![
                i64::try_from(ALLOWED_ID).expect("id fits"),
                CHAT_ID,
                MESSAGE_DATE
            ],
        )
        .expect("insert inbox");
        conn.execute(
            "INSERT INTO runs (chat_id, session_id, prompt_message_id, status, created_at, updated_at)
             VALUES (?1, 'ses_v6_existing', 'msg_v6', 'done', 100, 110)",
            [CHAT_ID],
        )
        .expect("insert run");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at,
                 expires_at, consumed_at, message_id, permission_request_id,
                 permission_action, permission_resources, permission_save, form_id
             ) VALUES (?1, 'busy_choice', ?2, ?3, 'ses_v6_existing', 'legacy v6 busy prompt',
                       100, 500, NULL, 82, NULL, NULL, NULL, NULL, NULL)",
            params![
                BUSY_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert busy action");
        conn.execute(
            "INSERT INTO pending_forms (
                 form_id, session_id, chat_id, from_id, title, fields_json,
                 current_field, answers_json, status, created_at, expires_at,
                 settled_at, message_id
             ) VALUES ('frm_v6', 'ses_v6_existing', ?1, ?2, 'Legacy v6 form',
                       '[]', 0, '{}', 'active', 100, 500, NULL, NULL)",
            params![CHAT_ID, i64::try_from(ALLOWED_ID).expect("id fits")],
        )
        .expect("insert pending form");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at,
                 expires_at, consumed_at, message_id, permission_request_id,
                 permission_action, permission_resources, permission_save, form_id
             ) VALUES (?1, 'form_choice', ?2, ?3, 'ses_v6_existing', '',
                       100, 500, NULL, NULL, NULL, NULL, NULL, NULL, 'frm_v6')",
            params![
                FORM_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert form action");
        conn.execute(
            "INSERT INTO queued_prompts (
                 chat_id, session_id, prompt_text, prompt_message_id, priority, created_at
             ) VALUES (?1, 'ses_v6_existing', 'legacy queued prompt', 'msg_queued_v6', 0, 100)",
            [CHAT_ID],
        )
        .expect("insert queued prompt");
        conn.pragma_update(None, "user_version", 6_i64)
            .expect("set v6 user_version");
    }

    let store = Store::open(&path).expect("migrate v6 to v7");
    assert_eq!(
        store.get_project(CHAT_ID).expect("project"),
        Some("ghostlink".to_owned())
    );
    assert_eq!(
        store.get_session(CHAT_ID).expect("session"),
        Some("ses_v6_existing".to_owned())
    );
    assert_eq!(store.list_all().expect("inbox").len(), 1);
    assert_eq!(
        store.list_all().expect("inbox")[0].text.as_deref(),
        Some("legacy v6 text")
    );
    assert!(store.get_run(1).expect("run").is_some());
    let busy = store
        .get_pending_action(BUSY_KEY)
        .expect("action lookup")
        .expect("pending action preserved");
    assert_eq!(busy.prompt_text, "legacy v6 busy prompt");
    assert_eq!(store.list_active_forms().expect("forms").len(), 1);
    assert_eq!(
        store
            .list_queued_prompts("ses_v6_existing")
            .expect("queue")
            .len(),
        1
    );
    assert!(store.list_outbox().expect("outbox").is_empty());
    assert_eq!(
        store.outbox_counts().expect("counts"),
        ghost_link_store::OutboxCounts::default()
    );

    let enqueued = store
        .enqueue_outbox(&ghost_link_store::NewOutboxMessage::text(
            CHAT_ID,
            "after migration",
            1_000,
        ))
        .expect("outbox usable after migration");
    assert!(enqueued.inserted);
    drop(store);

    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(version, 10);
    let outbox_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM outbox", [], |row| row.get(0))
        .expect("count outbox");
    assert_eq!(outbox_count, 1);
}

#[test]
fn runtime_state_round_trips_validates_keys_and_survives_reopen() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let store = Store::open(&path).expect("open store");
        assert_eq!(
            store
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("missing state"),
            None
        );
        store
            .set_runtime_state(RUNTIME_STATE_LAST_POLL_AT, 1_700_000_000)
            .expect("insert state");
        assert_eq!(
            store
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("read state"),
            Some(1_700_000_000)
        );
        store
            .set_runtime_state(RUNTIME_STATE_LAST_POLL_AT, 1_700_000_123)
            .expect("update state");
        assert_eq!(
            store
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("read updated state"),
            Some(1_700_000_123)
        );
        store
            .set_runtime_state("other_marker", i64::MAX)
            .expect("store extreme value");
        assert_eq!(
            store.get_runtime_state("other_marker").expect("extreme"),
            Some(i64::MAX)
        );
        for invalid in [
            "",
            " ",
            "Upper",
            "bad-key",
            "bad key",
            "a.b",
            "a:b",
            &"a".repeat(65),
        ] {
            assert!(
                matches!(
                    store.get_runtime_state(invalid),
                    Err(StoreError::InvalidInput(_))
                ),
                "get key {invalid:?} must be rejected"
            );
            assert!(
                matches!(
                    store.set_runtime_state(invalid, 1),
                    Err(StoreError::InvalidInput(_))
                ),
                "set key {invalid:?} must be rejected"
            );
        }
        assert_eq!(
            store.get_runtime_state("missing_key").expect("missing"),
            None
        );
    }
    let store = Store::open(&path).expect("reopen store");
    assert_eq!(
        store
            .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
            .expect("persisted state"),
        Some(1_700_000_123)
    );
    assert_eq!(
        store.get_runtime_state("other_marker").expect("persisted"),
        Some(i64::MAX)
    );
}

#[test]
fn stale_message_pending_action_is_kind_user_chat_and_ttl_bound() {
    const KEY: &str = "cccccccccccccccccccccccccccccccc";
    const OTHER_KEY: &str = "dddddddddddddddddddddddddddddddd";
    let store = Store::open_in_memory().expect("open store");
    let action = NewPendingAction {
        key: KEY.to_owned(),
        kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
        chat_id: CHAT_ID,
        from_id: ALLOWED_ID,
        session_id: None,
        prompt_text: "stale sensitive message body".to_owned(),
        message_id: Some(501),
        permission: None,
        form_id: None,
        created_at: 1_000,
        expires_at: 1_300,
        attachments: Vec::new(),
    };
    let debug = format!("{action:?}");
    assert!(debug.contains("[REDACTED]"), "{debug}");
    assert!(!debug.contains(KEY), "{debug}");
    assert!(!debug.contains("stale sensitive message body"), "{debug}");

    let created = store
        .create_pending_action(&action)
        .expect("create stale action");
    assert_eq!(created.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(created.prompt_text, "stale sensitive message body");
    assert_eq!(created.session_id, None);
    let created_debug = format!("{created:?}");
    assert!(!created_debug.contains(KEY), "{created_debug}");
    assert!(
        !created_debug.contains("stale sensitive message body"),
        "{created_debug}"
    );

    // Blank prompt text is rejected for stale actions like other non-permission kinds.
    let mut blank = action.clone();
    blank.key = OTHER_KEY.to_owned();
    blank.prompt_text = "   ".to_owned();
    assert!(matches!(
        store.create_pending_action(&blank),
        Err(StoreError::InvalidInput(_))
    ));

    // Duplicate key is rejected and does not leak content.
    let duplicate = store
        .create_pending_action(&action)
        .expect_err("duplicate stale key");
    assert!(matches!(duplicate, StoreError::PendingActionExists));
    assert!(
        !duplicate
            .to_string()
            .contains("stale sensitive message body")
    );

    // Wrong prefix/kind never consumes or returns the action.
    assert_eq!(
        store
            .take_pending_action_for_kind(KEY, ALLOWED_ID, CHAT_ID, 1_100, "busy_choice")
            .expect("wrong kind"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .take_pending_action_for_kind(
                KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_100,
                PENDING_ACTION_KIND_PERMISSION_CHOICE
            )
            .expect("wrong permission kind"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .take_pending_action_for_kind(
                KEY,
                ALLOWED_ID + 1,
                CHAT_ID,
                1_100,
                PENDING_ACTION_KIND_STALE_MESSAGE
            )
            .expect("wrong user"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .take_pending_action_for_kind(
                KEY,
                ALLOWED_ID,
                CHAT_ID + 1,
                1_100,
                PENDING_ACTION_KIND_STALE_MESSAGE
            )
            .expect("wrong chat"),
        TakePendingAction::NotFoundOrUnauthorized
    );
    assert_eq!(
        store
            .get_pending_action(KEY)
            .expect("get")
            .expect("row")
            .consumed_at,
        None
    );

    // Exact TTL boundary (`expires_at <= now`) is expired without consuming.
    assert_eq!(
        store
            .take_pending_action_for_kind(
                KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_300,
                PENDING_ACTION_KIND_STALE_MESSAGE
            )
            .expect("expired boundary"),
        TakePendingAction::Expired
    );
    assert_eq!(
        store
            .get_pending_action(KEY)
            .expect("get")
            .expect("row")
            .consumed_at,
        None
    );

    // Valid strictly before expiry, consumed exactly once.
    let taken = match store
        .take_pending_action_for_kind(
            KEY,
            ALLOWED_ID,
            CHAT_ID,
            1_299,
            PENDING_ACTION_KIND_STALE_MESSAGE,
        )
        .expect("take before expiry")
    {
        TakePendingAction::Taken(action) => action,
        other => panic!("expected taken stale action, got {other:?}"),
    };
    assert_eq!(taken.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(taken.prompt_text, "stale sensitive message body");
    assert_eq!(taken.message_id, Some(501));
    assert_eq!(taken.consumed_at, Some(1_299));
    assert_eq!(
        store
            .take_pending_action_for_kind(
                KEY,
                ALLOWED_ID,
                CHAT_ID,
                1_299,
                PENDING_ACTION_KIND_STALE_MESSAGE
            )
            .expect("double click"),
        TakePendingAction::NotFoundOrUnauthorized
    );
}

#[test]
fn stale_message_expiry_claim_clears_only_expired_stale_actions() {
    const STALE_EXPIRED: &str = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    const STALE_ACTIVE: &str = "fffffffffffffffffffffffffffffffe";
    const BUSY_EXPIRED: &str = "ffffffffffffffffffffffffffffffff";
    const PERMISSION_EXPIRED: &str = "abababababababababababababababab";
    let store = Store::open_in_memory().expect("open store");
    let stale = |key: &str, expires_at: i64| NewPendingAction {
        key: key.to_owned(),
        kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
        chat_id: CHAT_ID,
        from_id: ALLOWED_ID,
        session_id: None,
        prompt_text: "stale expiry body".to_owned(),
        message_id: Some(77),
        permission: None,
        form_id: None,
        attachments: Vec::new(),
        created_at: 100,
        expires_at,
    };
    store
        .create_pending_action(&stale(STALE_EXPIRED, 500))
        .expect("expired stale");
    store
        .create_pending_action(&stale(STALE_ACTIVE, 2_000))
        .expect("active stale");
    store
        .create_pending_action(&pending_action(BUSY_EXPIRED, CHAT_ID, ALLOWED_ID, 400))
        .expect("expired busy");
    store
        .create_pending_action(&permission_choice_action(
            PERMISSION_EXPIRED,
            "ses_perm_exp",
            "per_perm_exp",
            400,
        ))
        .expect("expired permission");

    let listed = store
        .list_unconsumed_stale_message_actions()
        .expect("list stale");
    assert_eq!(listed.len(), 2);
    assert!(
        listed
            .iter()
            .all(|action| action.kind == PENDING_ACTION_KIND_STALE_MESSAGE)
    );
    assert!(listed.iter().any(|action| action.key == STALE_EXPIRED));
    assert!(listed.iter().any(|action| action.key == STALE_ACTIVE));

    // Not-yet-expired and bounded at exact boundary.
    assert!(
        store
            .claim_expired_stale_message_action(STALE_ACTIVE, 499)
            .expect("active not expired")
            .is_none()
    );
    assert!(
        store
            .claim_expired_stale_message_action(STALE_EXPIRED, 499)
            .expect("before expiry")
            .is_none()
    );
    let claimed = store
        .claim_expired_stale_message_action(STALE_EXPIRED, 500)
        .expect("claim expiry")
        .expect("claimed");
    assert_eq!(claimed.key, STALE_EXPIRED);
    assert_eq!(claimed.consumed_at, Some(500));
    assert_eq!(claimed.message_id, Some(77));
    assert!(
        store
            .claim_expired_stale_message_action(STALE_EXPIRED, 501)
            .expect("second claim")
            .is_none()
    );
    // Claim never touches other kinds or not-yet-expired stale actions.
    for key in [BUSY_EXPIRED, PERMISSION_EXPIRED] {
        assert!(
            store
                .claim_expired_stale_message_action(key, 9_999)
                .expect("wrong kind")
                .is_none(),
            "key {key} must not be claimed"
        );
    }
    assert!(
        store
            .claim_expired_stale_message_action(STALE_ACTIVE, 1_999)
            .expect("active stale not expired yet")
            .is_none()
    );
    assert_eq!(
        store
            .get_pending_action(BUSY_EXPIRED)
            .expect("busy")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .get_pending_action(PERMISSION_EXPIRED)
            .expect("permission")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(
        store
            .list_unconsumed_stale_message_actions()
            .expect("list remaining")
            .len(),
        1
    );
    let claimed_debug = format!("{claimed:?}");
    assert!(
        !claimed_debug.contains("stale expiry body"),
        "{claimed_debug}"
    );
    assert!(!claimed_debug.contains(STALE_EXPIRED), "{claimed_debug}");
}

#[test]
fn migrates_v7_database_in_place_preserving_rows_and_adds_runtime_state_table() {
    const STALE_KEY: &str = "1234567890abcdef1234567890abcdef";
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let store = Store::open(&path).expect("create database with current schema");
        // Turn the current schema back into the v7 shape (no runtime_state).
        drop(store);
    }
    {
        let conn = Connection::open(&path).expect("open raw database");
        conn.execute_batch(
            "DROP TABLE chat_settings;
             DROP TABLE session_aliases;
             DROP TABLE bridge_cursors;
             DROP TABLE runtime_state;
             ALTER TABLE inbox DROP COLUMN attachment_json;
             ALTER TABLE pending_actions DROP COLUMN attachment_json;
             ALTER TABLE queued_prompts DROP COLUMN attachment_json;",
        )
        .expect("revert current schema to v7 shape");
        conn.pragma_update(None, "user_version", 7_i64)
            .expect("set v7 user_version");
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status,
                 received_at, updated_at
             ) VALUES (40, ?1, ?2, 'legacy v7 text', ?3, 'done', 100, 110)",
            params![
                i64::try_from(ALLOWED_ID).expect("id fits"),
                CHAT_ID,
                MESSAGE_DATE
            ],
        )
        .expect("insert inbox");
        conn.execute(
            "INSERT INTO chat_state (chat_id, session_id, project_name, updated_at)
             VALUES (?1, 'ses_v7_existing', 'ghostlink', 100)",
            [CHAT_ID],
        )
        .expect("insert chat_state");
        conn.execute(
            "INSERT INTO runs (
                 chat_id, session_id, prompt_message_id, status, created_at, updated_at
             ) VALUES (?1, 'ses_v7_existing', 'msg_v7', 'done', 100, 110)",
            [CHAT_ID],
        )
        .expect("insert run");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at,
                 expires_at, consumed_at, message_id, permission_request_id,
                 permission_action, permission_resources, permission_save, form_id
             ) VALUES (?1, 'stale_message', ?2, ?3, NULL, 'legacy v7 stale prompt',
                       100, 500, NULL, 88, NULL, NULL, NULL, NULL, NULL)",
            params![
                STALE_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert stale action");
        conn.execute(
            "INSERT INTO pending_forms (
                 form_id, session_id, chat_id, from_id, title, fields_json,
                 current_field, answers_json, status, created_at, expires_at,
                 settled_at, message_id
             ) VALUES ('frm_v7', 'ses_v7_existing', ?1, ?2, 'Legacy v7 form',
                       '[]', 0, '{}', 'active', 100, 500, NULL, NULL)",
            params![CHAT_ID, i64::try_from(ALLOWED_ID).expect("id fits")],
        )
        .expect("insert pending form");
        conn.execute(
            "INSERT INTO queued_prompts (
                 chat_id, session_id, prompt_text, prompt_message_id, priority, created_at
             ) VALUES (?1, 'ses_v7_existing', 'legacy v7 queued', 'msg_q_v7', 0, 100)",
            [CHAT_ID],
        )
        .expect("insert queued prompt");
        conn.execute(
            "INSERT INTO outbox (
                 chat_id, kind, payload, fallback_payload, parse_mode, filename,
                 caption, purpose, run_id, dedupe_key, status, attempts,
                 next_attempt_at, created_at, updated_at, sent_message_id,
                 last_error_kind
             ) VALUES (?1, 'text', ?2, NULL, NULL, NULL, NULL, 'notification', NULL,
                       'legacy-v7-dedupe', 'pending', 0, 1000, 1000, 1000, NULL, NULL)",
            params![CHAT_ID, b"legacy v7 outbox body".as_slice()],
        )
        .expect("insert outbox");
    }

    let store = Store::open(&path).expect("migrate v7 to v8");
    assert_eq!(
        store.get_session(CHAT_ID).expect("session"),
        Some("ses_v7_existing".to_owned())
    );
    assert_eq!(
        store.get_project(CHAT_ID).expect("project"),
        Some("ghostlink".to_owned())
    );
    assert_eq!(store.list_all().expect("inbox").len(), 1);
    assert_eq!(
        store.list_all().expect("inbox")[0].text.as_deref(),
        Some("legacy v7 text")
    );
    assert!(store.get_run(1).expect("run").is_some());
    let stale = store
        .get_pending_action(STALE_KEY)
        .expect("stale lookup")
        .expect("stale action preserved");
    assert_eq!(stale.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(stale.prompt_text, "legacy v7 stale prompt");
    assert_eq!(stale.message_id, Some(88));
    assert_eq!(store.list_active_forms().expect("forms").len(), 1);
    assert_eq!(
        store
            .list_queued_prompts("ses_v7_existing")
            .expect("queue")
            .len(),
        1
    );
    let outbox = store.list_outbox().expect("outbox");
    assert_eq!(outbox.len(), 1);
    assert_eq!(
        outbox[0].payload.as_deref(),
        Some(b"legacy v7 outbox body".as_slice())
    );
    assert_eq!(outbox[0].dedupe_key.as_deref(), Some("legacy-v7-dedupe"));
    assert_eq!(
        store
            .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
            .expect("runtime state usable after migration"),
        None
    );
    store
        .set_runtime_state(RUNTIME_STATE_LAST_POLL_AT, 1_234_567)
        .expect("set runtime state after migration");
    assert_eq!(
        store
            .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
            .expect("read runtime state"),
        Some(1_234_567)
    );
    drop(store);

    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(version, 10);
    let runtime_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM runtime_state", [], |row| row.get(0))
        .expect("count runtime_state");
    assert_eq!(runtime_rows, 1);
    let outbox_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM outbox", [], |row| row.get(0))
        .expect("count outbox");
    assert_eq!(outbox_count, 1);
}

fn sample_image_attachment() -> ImageAttachment {
    ImageAttachment {
        file_id: "secret-file-id-value".to_owned(),
        mime: ImageMime::Png,
        file_size: Some(2048),
        file_name: Some("private-screenshot.png".to_owned()),
    }
}

fn sample_album_attachments() -> Vec<MediaAttachment> {
    vec![
        MediaAttachment::Image(sample_image_attachment()),
        MediaAttachment::Image(ImageAttachment {
            file_id: "second-secret-file-id".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: Some(4096),
            file_name: Some("private-second.jpg".to_owned()),
        }),
    ]
}

fn accepted_with_attachment(
    update_id: i64,
    text: Option<&str>,
    attachment: MessageAttachment,
) -> ghost_link_core::AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(ALLOWED_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date: MESSAGE_DATE,
        attachment: Some(attachment),
    };
    match admit_update(&update, &[ALLOWED_ID]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("test update must be accepted: {reason}"),
    }
}

#[test]
fn attachment_metadata_round_trips_through_inbox_pending_and_queued_with_restart() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let attachment = sample_image_attachment();
    let media = vec![MediaAttachment::Image(attachment.clone())];
    let album = sample_album_attachments();
    let accepted = accepted_with_attachment(
        501,
        Some("caption text"),
        MessageAttachment::Image(attachment.clone()),
    );
    let new_entry = NewInboxEntry::from_accepted(&accepted, RECEIVED_AT);
    assert_eq!(new_entry.attachments, media);
    let new_debug = format!("{new_entry:?}");
    assert!(!new_debug.contains("secret-file-id-value"), "{new_debug}");
    assert!(!new_debug.contains("private-screenshot.png"), "{new_debug}");
    assert!(!new_debug.contains("caption text"), "{new_debug}");

    let pending_key = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let album_pending_key = "abababababababababababababababab";
    let queued_id = "msg_image_queued_1";
    let album_queued_id = "msg_album_queued_1";
    {
        let store = Store::open(&path).expect("open store");
        assert!(store.insert_received(&new_entry).expect("insert inbox"));
        // Duplicate update_id redelivery is ignored and keeps the first row.
        let duplicate_accepted = accepted_with_attachment(
            501,
            Some("duplicate caption"),
            MessageAttachment::Unsupported,
        );
        let duplicate = NewInboxEntry::from_accepted(&duplicate_accepted, RECEIVED_AT + 5);
        assert!(
            !store
                .insert_received(&duplicate)
                .expect("duplicate ignored")
        );
        let stored_inbox = store.get(501).expect("get inbox").expect("row");
        assert_eq!(stored_inbox.attachments, media);
        assert_eq!(stored_inbox.text.as_deref(), Some("caption text"));
        let inbox_debug = format!("{stored_inbox:?}");
        assert!(
            !inbox_debug.contains("secret-file-id-value"),
            "{inbox_debug}"
        );
        assert!(
            !inbox_debug.contains("private-screenshot.png"),
            "{inbox_debug}"
        );

        // The stored JSON is the v2 list representation even for one item.
        let dir_path = path.clone();
        assert_eq!(
            raw_attachment_json(&dir_path, "inbox", "update_id", 501),
            Some(
                r#"{"version":2,"attachments":[{"kind":"image","file_id":"secret-file-id-value","mime":"image/png","file_size":2048,"file_name":"private-screenshot.png"}]}"#
                    .to_owned()
            )
        );

        let pending = store
            .create_pending_action(&NewPendingAction {
                key: pending_key.to_owned(),
                kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
                chat_id: CHAT_ID,
                from_id: ALLOWED_ID,
                session_id: None,
                prompt_text: String::new(),
                message_id: None,
                permission: None,
                form_id: None,
                attachments: media.clone(),
                created_at: 1_000,
                expires_at: 5_000,
            })
            .expect("create pending image action");
        assert_eq!(pending.attachments, media);
        assert_eq!(pending.prompt_text, "");
        let pending_debug = format!("{pending:?}");
        assert!(
            !pending_debug.contains("secret-file-id-value"),
            "{pending_debug}"
        );
        assert!(
            !pending_debug.contains("private-screenshot.png"),
            "{pending_debug}"
        );

        let album_pending = store
            .create_pending_action(&NewPendingAction {
                key: album_pending_key.to_owned(),
                kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
                chat_id: CHAT_ID,
                from_id: ALLOWED_ID,
                session_id: None,
                prompt_text: "album caption".to_owned(),
                message_id: None,
                permission: None,
                form_id: None,
                attachments: album.clone(),
                created_at: 1_000,
                expires_at: 5_000,
            })
            .expect("create pending album action");
        assert_eq!(album_pending.attachments, album);

        let queued = store
            .enqueue_prompt(&NewQueuedPrompt {
                chat_id: CHAT_ID,
                session_id: "ses_image_existing".to_owned(),
                prompt_text: String::new(),
                prompt_message_id: queued_id.to_owned(),
                priority: 0,
                created_at: 1_000,
                attachments: media.clone(),
            })
            .expect("enqueue image prompt");
        assert_eq!(queued.attachments, media);
        let queued_debug = format!("{queued:?}");
        assert!(
            !queued_debug.contains("secret-file-id-value"),
            "{queued_debug}"
        );
        assert!(
            !queued_debug.contains("private-screenshot.png"),
            "{queued_debug}"
        );

        let album_queued = store
            .enqueue_prompt(&NewQueuedPrompt {
                chat_id: CHAT_ID,
                session_id: "ses_image_existing".to_owned(),
                prompt_text: "album caption".to_owned(),
                prompt_message_id: album_queued_id.to_owned(),
                priority: 0,
                created_at: 1_001,
                attachments: album.clone(),
            })
            .expect("enqueue album prompt");
        assert_eq!(album_queued.attachments, album);
    }

    // Reopen to verify persistence across restart.
    let store = Store::open(&path).expect("reopen store");
    assert_eq!(
        store.get(501).expect("inbox").expect("row").attachments,
        media
    );
    let stored_pending = store
        .get_pending_action(pending_key)
        .expect("pending lookup")
        .expect("pending row");
    assert_eq!(stored_pending.attachments, media);
    assert_eq!(stored_pending.prompt_text, "");
    let stored_album_pending = store
        .get_pending_action(album_pending_key)
        .expect("album pending lookup")
        .expect("album pending row");
    assert_eq!(stored_album_pending.attachments, album);
    let taken = store
        .take_pending_action_for_kind(
            pending_key,
            ALLOWED_ID,
            CHAT_ID,
            2_000,
            PENDING_ACTION_KIND_STALE_MESSAGE,
        )
        .expect("take pending");
    match taken {
        TakePendingAction::Taken(action) => {
            assert_eq!(action.attachments, media);
        }
        other => panic!("expected taken, got {other:?}"),
    }
    let listed = store
        .list_queued_prompts("ses_image_existing")
        .expect("list queued");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].prompt_message_id, queued_id);
    assert_eq!(listed[0].attachments, media);
    assert_eq!(listed[1].prompt_message_id, album_queued_id);
    assert_eq!(listed[1].attachments, album);
    let dequeued = store
        .dequeue_next_prompt("ses_image_existing")
        .expect("dequeue")
        .expect("queued row");
    assert_eq!(dequeued.prompt_message_id, queued_id);
    assert_eq!(dequeued.attachments, media);
    assert_eq!(dequeued.prompt_text, "");
    let dequeued_album = store
        .dequeue_next_prompt("ses_image_existing")
        .expect("dequeue album")
        .expect("queued album row");
    assert_eq!(dequeued_album.prompt_message_id, album_queued_id);
    assert_eq!(dequeued_album.attachments, album);

    // All attachment columns contain only v2 metadata JSON (no bytes/base64/data URLs).
    let conn = Connection::open(&path).expect("open raw connection");
    for table in ["inbox", "pending_actions", "queued_prompts"] {
        let mut statement = conn
            .prepare(&format!(
                "SELECT attachment_json FROM {table} WHERE attachment_json IS NOT NULL"
            ))
            .expect("prepare metadata scan");
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query metadata scan");
        for raw in rows {
            let raw = raw.expect("metadata row");
            assert!(raw.contains("\"version\":2"), "{table}: {raw}");
            assert!(raw.contains("\"attachments\":["), "{table}: {raw}");
            let lower = raw.to_ascii_lowercase();
            assert!(!lower.contains("data:"), "{table}: {raw}");
            assert!(!lower.contains("base64"), "{table}: {raw}");
        }
    }
}

fn raw_attachment_json(
    path: &std::path::Path,
    table: &str,
    key_column: &str,
    key_value: i64,
) -> Option<String> {
    let conn = Connection::open(path).expect("open raw connection");
    let sql = format!("SELECT attachment_json FROM {table} WHERE {key_column} = ?1");
    let value: Option<String> = conn
        .query_row(&sql, [key_value], |row| row.get(0))
        .optional()
        .expect("query attachment_json");
    value
}

#[test]
fn legacy_v9_single_image_object_decodes_as_one_item_list() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let store = Store::open(&path).expect("open store");
    let entry = NewInboxEntry {
        update_id: 510,
        from_id: ALLOWED_ID,
        chat_id: CHAT_ID,
        text: Some("legacy caption".to_owned()),
        message_date: MESSAGE_DATE,
        received_at: RECEIVED_AT,
        attachments: Vec::new(),
    };
    store.insert_received(&entry).expect("insert");
    {
        let conn = Connection::open(&path).expect("open raw connection");
        conn.execute(
            r#"UPDATE inbox SET attachment_json = '{"kind":"image","file_id":"legacy-file-id","mime":"image/jpeg","file_size":1234,"file_name":"legacy.jpg"}' WHERE update_id = 510"#,
            [],
        )
        .expect("write legacy metadata");
    }
    let stored = store.get(510).expect("get").expect("row");
    assert_eq!(
        stored.attachments,
        vec![MediaAttachment::Image(ImageAttachment {
            file_id: "legacy-file-id".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: Some(1234),
            file_name: Some("legacy.jpg".to_owned()),
        })]
    );
    assert_eq!(SCHEMA_VERSION, 10);
}

#[test]
fn pdf_attachment_metadata_round_trips_through_inbox_pending_and_queued_with_restart() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let pdf = PdfAttachment {
        file_id: "secret-pdf-file-id".to_owned(),
        file_size: Some(4096),
        file_name: Some("secret-report.pdf".to_owned()),
    };
    let media = vec![MediaAttachment::Pdf(pdf.clone())];
    let accepted = accepted_with_attachment(
        505,
        Some("pdf caption"),
        MessageAttachment::Pdf(pdf.clone()),
    );
    let new_entry = NewInboxEntry::from_accepted(&accepted, RECEIVED_AT);
    assert_eq!(new_entry.attachments, media);
    let new_debug = format!("{new_entry:?}");
    for secret in ["secret-pdf-file-id", "secret-report.pdf", "pdf caption"] {
        assert!(!new_debug.contains(secret), "leak {secret}: {new_debug}");
    }

    let pending_key = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
    let queued_id = "msg_pdf_queued_1";
    {
        let store = Store::open(&path).expect("open store");
        assert!(store.insert_received(&new_entry).expect("insert inbox"));
        let stored_inbox = store.get(505).expect("get inbox").expect("row");
        assert_eq!(stored_inbox.attachments, media);
        assert_eq!(stored_inbox.text.as_deref(), Some("pdf caption"));
        let inbox_debug = format!("{stored_inbox:?}");
        for secret in ["secret-pdf-file-id", "secret-report.pdf", "pdf caption"] {
            assert!(
                !inbox_debug.contains(secret),
                "leak {secret}: {inbox_debug}"
            );
        }
        assert_eq!(
            raw_attachment_json(&path, "inbox", "update_id", 505),
            Some(
                r#"{"version":2,"attachments":[{"kind":"pdf","file_id":"secret-pdf-file-id","mime":"application/pdf","file_size":4096,"file_name":"secret-report.pdf"}]}"#
                    .to_owned()
            )
        );

        let pending = store
            .create_pending_action(&NewPendingAction {
                key: pending_key.to_owned(),
                kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
                chat_id: CHAT_ID,
                from_id: ALLOWED_ID,
                session_id: None,
                prompt_text: "pdf caption".to_owned(),
                message_id: None,
                permission: None,
                form_id: None,
                attachments: media.clone(),
                created_at: 1_000,
                expires_at: 5_000,
            })
            .expect("create pending pdf action");
        assert_eq!(pending.attachments, media);
        let pending_debug = format!("{pending:?}");
        for secret in ["secret-pdf-file-id", "secret-report.pdf", "pdf caption"] {
            assert!(
                !pending_debug.contains(secret),
                "leak {secret}: {pending_debug}"
            );
        }

        let queued = store
            .enqueue_prompt(&NewQueuedPrompt {
                chat_id: CHAT_ID,
                session_id: "ses_pdf_existing".to_owned(),
                prompt_text: "pdf caption".to_owned(),
                prompt_message_id: queued_id.to_owned(),
                priority: 0,
                created_at: 1_000,
                attachments: media.clone(),
            })
            .expect("enqueue pdf prompt");
        assert_eq!(queued.attachments, media);
        let queued_debug = format!("{queued:?}");
        for secret in ["secret-pdf-file-id", "secret-report.pdf", "pdf caption"] {
            assert!(
                !queued_debug.contains(secret),
                "leak {secret}: {queued_debug}"
            );
        }

        // Oversized-but-valid metadata up to 1 GiB is retained for pre-download refusal.
        let oversized = PdfAttachment {
            file_id: "oversized-pdf".to_owned(),
            file_size: Some(MAX_PDF_ATTACHMENT_BYTES + 1),
            file_name: None,
        };
        let oversized_entry = NewInboxEntry {
            update_id: 506,
            from_id: ALLOWED_ID,
            chat_id: CHAT_ID,
            text: None,
            message_date: MESSAGE_DATE,
            received_at: RECEIVED_AT,
            attachments: vec![MediaAttachment::Pdf(oversized.clone())],
        };
        assert!(
            store
                .insert_received(&oversized_entry)
                .expect("insert oversized pdf metadata")
        );
        assert_eq!(
            store.get(506).expect("get").expect("row").attachments,
            vec![MediaAttachment::Pdf(oversized)]
        );
    }

    let store = Store::open(&path).expect("reopen store");
    assert_eq!(
        store.get(505).expect("inbox").expect("row").attachments,
        media
    );
    let stored_pending = store
        .get_pending_action(pending_key)
        .expect("pending lookup")
        .expect("pending row");
    assert_eq!(stored_pending.attachments, media);
    assert_eq!(stored_pending.prompt_text, "pdf caption");
    let listed = store
        .list_queued_prompts("ses_pdf_existing")
        .expect("list queued");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].attachments, media);
    let dequeued = store
        .dequeue_next_prompt("ses_pdf_existing")
        .expect("dequeue")
        .expect("queued row");
    assert_eq!(dequeued.prompt_message_id, queued_id);
    assert_eq!(dequeued.attachments, media);
    assert_eq!(SCHEMA_VERSION, 10);

    let conn = Connection::open(&path).expect("open raw connection");
    for table in ["inbox", "pending_actions", "queued_prompts"] {
        let mut statement = conn
            .prepare(&format!(
                "SELECT attachment_json FROM {table} WHERE attachment_json IS NOT NULL"
            ))
            .expect("prepare metadata scan");
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query metadata scan");
        for raw in rows {
            let raw = raw.expect("metadata row");
            assert!(raw.contains("\"version\":2"), "{table}: {raw}");
            let lower = raw.to_ascii_lowercase();
            assert!(!lower.contains("data:"), "{table}: {raw}");
            assert!(!lower.contains("base64"), "{table}: {raw}");
        }
    }
}

#[test]
fn invalid_pdf_attachment_metadata_is_rejected_on_write_and_read() {
    let store = Store::open_in_memory().expect("open store");
    let invalid = PdfAttachment {
        file_id: "data:application/pdf;base64,AAAA".to_owned(),
        file_size: None,
        file_name: None,
    };
    for candidate in [
        invalid,
        PdfAttachment {
            file_id: "valid".to_owned(),
            file_size: Some(0),
            file_name: None,
        },
        PdfAttachment {
            file_id: "valid".to_owned(),
            file_size: Some(MAX_PDF_REPORTED_FILE_SIZE + 1),
            file_name: None,
        },
        PdfAttachment {
            file_id: "valid".to_owned(),
            file_size: None,
            file_name: Some("base64-name.pdf".to_owned()),
        },
    ] {
        let error = store
            .insert_received(&NewInboxEntry {
                update_id: 610,
                from_id: ALLOWED_ID,
                chat_id: CHAT_ID,
                text: Some("caption".to_owned()),
                message_date: MESSAGE_DATE,
                received_at: RECEIVED_AT,
                attachments: vec![MediaAttachment::Pdf(candidate)],
            })
            .expect_err("invalid pdf metadata rejected on write");
        assert!(matches!(error, StoreError::InvalidInput(_)), "{error:?}");
    }

    // PDFs cannot be mixed into multi-item/album metadata lists.
    let mixed = vec![
        MediaAttachment::Pdf(PdfAttachment {
            file_id: "pdf-mixed".to_owned(),
            file_size: Some(10),
            file_name: None,
        }),
        MediaAttachment::Image(sample_image_attachment()),
    ];
    let error = store
        .insert_received(&NewInboxEntry {
            update_id: 611,
            from_id: ALLOWED_ID,
            chat_id: CHAT_ID,
            text: Some("caption".to_owned()),
            message_date: MESSAGE_DATE,
            received_at: RECEIVED_AT,
            attachments: mixed,
        })
        .expect_err("pdf in multi-item list rejected");
    assert!(matches!(error, StoreError::InvalidInput(_)));

    // Corrupt stored PDF metadata fails as InvalidData without echoing content.
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let store = Store::open(&path).expect("open store");
    store
        .insert_received(&entry(612, Some("text"), RECEIVED_AT))
        .expect("insert");
    let valid_pdf_json = r#"{"kind":"pdf","file_id":"ok","mime":"application/pdf"}"#;
    let cases = [
        r#"{"kind":"pdf","file_id":"ok","mime":"image/png"}"#.to_owned(),
        r#"{"kind":"pdf","file_id":"ok","mime":"application/pdf","file_size":0}"#.to_owned(),
        format!(
            r#"{{"kind":"pdf","file_id":"ok","mime":"application/pdf","file_size":{}}}"#,
            MAX_PDF_REPORTED_FILE_SIZE + 1
        ),
        r#"{"kind":"pdf","file_id":"bad id","mime":"application/pdf"}"#.to_owned(),
        r#"{"kind":"pdf","file_id":"data:application/pdf;base64,AAAA","mime":"application/pdf"}"#.to_owned(),
        r#"{"kind":"pdf","file_id":"ok","mime":"application/pdf","file_name":"base64.pdf"}"#.to_owned(),
        r#"{"version":2,"attachments":[{"kind":"pdf","file_id":"ok","mime":"application/pdf"},{"kind":"image","file_id":"img","mime":"image/png"}]}"#.to_owned(),
        r#"{"version":2,"attachments":[{"kind":"pdf","file_id":"ok","mime":"application/pdf","extra":true}]}"#.to_owned(),
    ];
    for raw in cases {
        let conn = Connection::open(&path).expect("open raw connection");
        conn.execute(
            "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 612",
            [raw.as_str()],
        )
        .expect("write corrupt pdf metadata");
        drop(conn);
        let error = store.get(612).expect_err("corrupt pdf metadata rejected");
        assert!(
            matches!(error, StoreError::InvalidData(_)),
            "{raw}: {error:?}"
        );
        let rendered = format!("{error}");
        assert!(!rendered.contains("base64"), "{rendered}");
        assert!(!rendered.contains("data:application"), "{rendered}");
    }

    let conn = Connection::open(&path).expect("open raw connection");
    conn.execute(
        "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 612",
        [valid_pdf_json],
    )
    .expect("restore valid legacy pdf metadata");
    drop(conn);
    assert_eq!(
        store.get(612).expect("get").expect("row").attachments,
        vec![MediaAttachment::Pdf(PdfAttachment {
            file_id: "ok".to_owned(),
            file_size: None,
            file_name: None,
        })]
    );
    assert_eq!(PDF_MIME, "application/pdf");
}

#[test]
fn attachment_metadata_validation_rejects_invalid_and_forbidden_contexts() {
    let store = Store::open_in_memory().expect("open store");
    let attachment = sample_image_attachment();
    let media = vec![MediaAttachment::Image(attachment.clone())];

    // Empty prompt text without an attachment is still rejected.
    let error = store
        .create_pending_action(&NewPendingAction {
            key: "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
            kind: PENDING_ACTION_KIND_BUSY_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: ALLOWED_ID,
            session_id: Some("ses_test".to_owned()),
            prompt_text: String::new(),
            message_id: None,
            permission: None,
            form_id: None,
            attachments: Vec::new(),
            created_at: 1_000,
            expires_at: 5_000,
        })
        .expect_err("empty text without attachment");
    assert!(matches!(error, StoreError::InvalidInput(_)));

    let error = store
        .enqueue_prompt(&NewQueuedPrompt {
            chat_id: CHAT_ID,
            session_id: "ses_test".to_owned(),
            prompt_text: String::new(),
            prompt_message_id: "msg_empty".to_owned(),
            priority: 0,
            created_at: 1_000,
            attachments: Vec::new(),
        })
        .expect_err("empty queued text without attachment");
    assert!(matches!(error, StoreError::InvalidInput(_)));

    // Invalid image metadata is rejected on every path.
    let invalid_attachment = MediaAttachment::Image(ImageAttachment {
        file_id: "bad id with space".to_owned(),
        mime: ImageMime::Jpeg,
        file_size: Some(10),
        file_name: None,
    });
    let error = store
        .insert_received(&NewInboxEntry {
            update_id: 601,
            from_id: ALLOWED_ID,
            chat_id: CHAT_ID,
            text: Some("caption".to_owned()),
            message_date: MESSAGE_DATE,
            received_at: RECEIVED_AT,
            attachments: vec![invalid_attachment.clone()],
        })
        .expect_err("invalid inbox attachment");
    assert!(matches!(error, StoreError::InvalidInput(_)));
    let error = store
        .enqueue_prompt(&NewQueuedPrompt {
            chat_id: CHAT_ID,
            session_id: "ses_test".to_owned(),
            prompt_text: "caption".to_owned(),
            prompt_message_id: "msg_bad_attachment".to_owned(),
            priority: 0,
            created_at: 1_000,
            attachments: vec![invalid_attachment],
        })
        .expect_err("invalid queued attachment");
    assert!(matches!(error, StoreError::InvalidInput(_)));

    // Too many attachment items are rejected.
    let too_many = vec![media[0].clone(); MAX_ALBUM_IMAGES + 1];
    let error = store
        .insert_received(&NewInboxEntry {
            update_id: 602,
            from_id: ALLOWED_ID,
            chat_id: CHAT_ID,
            text: Some("caption".to_owned()),
            message_date: MESSAGE_DATE,
            received_at: RECEIVED_AT,
            attachments: too_many,
        })
        .expect_err("too many inbox attachments");
    assert!(matches!(error, StoreError::InvalidInput(_)));

    // Permission and form pending actions must not carry attachments.
    let error = store
        .create_pending_action(&NewPendingAction {
            key: "cccccccccccccccccccccccccccccccc".to_owned(),
            kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: ALLOWED_ID,
            session_id: Some("ses_test".to_owned()),
            prompt_text: String::new(),
            message_id: None,
            permission: Some(PendingPermission {
                request_id: "per_test_1".to_owned(),
                action: "shell".to_owned(),
                resources: vec!["ls".to_owned()],
                save: vec!["ls".to_owned()],
            }),
            form_id: None,
            attachments: media.clone(),
            created_at: 1_000,
            expires_at: 5_000,
        })
        .expect_err("permission action with attachment");
    assert!(matches!(error, StoreError::InvalidInput(_)));
    let error = store
        .create_pending_action(&NewPendingAction {
            key: "dddddddddddddddddddddddddddddddd".to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: ALLOWED_ID,
            session_id: Some("ses_test".to_owned()),
            prompt_text: String::new(),
            message_id: None,
            permission: None,
            form_id: Some("frm_test".to_owned()),
            attachments: media,
            created_at: 1_000,
            expires_at: 5_000,
        })
        .expect_err("form action with attachment");
    assert!(matches!(error, StoreError::InvalidInput(_)));
}

#[test]
fn migrates_v8_database_in_place_preserving_rows_and_adds_attachment_columns() {
    const STALE_KEY: &str = "1234567890abcdef1234567890abcdef";
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    {
        let store = Store::open(&path).expect("create database with current schema");
        drop(store);
    }
    {
        let conn = Connection::open(&path).expect("open raw database");
        conn.execute_batch(
            "DROP TABLE chat_settings;
             DROP TABLE session_aliases;
             DROP TABLE bridge_cursors;
             ALTER TABLE inbox DROP COLUMN attachment_json;
             ALTER TABLE pending_actions DROP COLUMN attachment_json;
             ALTER TABLE queued_prompts DROP COLUMN attachment_json;",
        )
        .expect("revert current schema to v8 shape");
        conn.pragma_update(None, "user_version", 8_i64)
            .expect("set v8 user_version");
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status,
                 received_at, updated_at
             ) VALUES (40, ?1, ?2, 'legacy v8 text', ?3, 'done', 100, 110)",
            params![
                i64::try_from(ALLOWED_ID).expect("id fits"),
                CHAT_ID,
                MESSAGE_DATE
            ],
        )
        .expect("insert v8 inbox");
        conn.execute(
            "INSERT INTO pending_actions (
                 key, kind, chat_id, from_id, session_id, prompt_text, created_at,
                 expires_at, consumed_at, message_id, permission_request_id,
                 permission_action, permission_resources, permission_save, form_id
             ) VALUES (?1, 'stale_message', ?2, ?3, NULL, 'legacy v8 stale prompt',
                       100, 500, NULL, 88, NULL, NULL, NULL, NULL, NULL)",
            params![
                STALE_KEY,
                CHAT_ID,
                i64::try_from(ALLOWED_ID).expect("id fits")
            ],
        )
        .expect("insert v8 pending action");
        conn.execute(
            "INSERT INTO queued_prompts (
                 chat_id, session_id, prompt_text, prompt_message_id, priority, created_at
             ) VALUES (?1, 'ses_v8_existing', 'legacy v8 queued', 'msg_q_v8', 0, 100)",
            [CHAT_ID],
        )
        .expect("insert v8 queued prompt");
    }

    let store = Store::open(&path).expect("migrate v8 to v9");
    let inbox = store.list_all().expect("inbox");
    assert_eq!(inbox.len(), 1);
    assert_eq!(inbox[0].text.as_deref(), Some("legacy v8 text"));
    assert!(inbox[0].attachments.is_empty());
    let stale = store
        .get_pending_action(STALE_KEY)
        .expect("pending lookup")
        .expect("pending preserved");
    assert_eq!(stale.prompt_text, "legacy v8 stale prompt");
    assert!(stale.attachments.is_empty());
    let queued = store
        .list_queued_prompts("ses_v8_existing")
        .expect("queued list");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt_text, "legacy v8 queued");
    assert!(queued[0].attachments.is_empty());

    // New attachment columns are usable after the migration.
    let attachment = sample_image_attachment();
    let accepted = accepted_with_attachment(
        41,
        Some("new caption"),
        MessageAttachment::Image(attachment.clone()),
    );
    assert!(
        store
            .insert_received(&NewInboxEntry::from_accepted(&accepted, 120))
            .expect("insert attachment inbox after migration")
    );
    assert_eq!(
        store.get(41).expect("inbox").expect("row").attachments,
        vec![MediaAttachment::Image(attachment)]
    );
    drop(store);

    let conn = Connection::open(&path).expect("open migrated raw database");
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version");
    assert_eq!(version, SCHEMA_VERSION);
    assert_eq!(version, 10);
    for table in ["inbox", "pending_actions", "queued_prompts"] {
        let has_column: i64 = conn
            .query_row(
                &format!("SELECT COUNT(*) FROM pragma_table_info('{table}') WHERE name = 'attachment_json'"),
                [],
                |row| row.get(0),
            )
            .expect("table_info");
        assert_eq!(has_column, 1, "{table} must have attachment_json");
    }
}

#[test]
fn corrupt_stored_attachment_metadata_is_rejected_as_invalid_data() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let store = Store::open(&path).expect("open store");
    assert!(
        store
            .insert_received(&entry(700, Some("text"), RECEIVED_AT))
            .expect("insert")
    );
    let cases = [
        // Invalid legacy metadata.
        r#"{"kind":"image","file_id":"bad id","mime":"image/png"}"#,
        // Unknown legacy kind.
        r#"{"kind":"other"}"#,
        // Unknown fields/embedded payload in v2.
        r#"{"version":2,"attachments":[{"kind":"image","file_id":"ok","mime":"image/png","base64":"AAAA"}]}"#,
        // Data URL/base64 markers are never valid metadata.
        r#"{"version":2,"attachments":[{"kind":"image","file_id":"data:image/png;base64,AAAA","mime":"image/png"}]}"#,
        // Unsupported kind, MIME, bad size, empty list, wrong version, over-limit count.
        r#"{"version":2,"attachments":[{"kind":"pdf","file_id":"ok","mime":"image/png"}]}"#,
        r#"{"version":2,"attachments":[{"kind":"image","file_id":"ok","mime":"image/gif"}]}"#,
        r#"{"version":2,"attachments":[{"kind":"image","file_id":"ok","mime":"image/png","file_size":0}]}"#,
        r#"{"version":2,"attachments":[]}"#,
        r#"{"version":1,"attachments":[{"kind":"image","file_id":"ok","mime":"image/png"}]}"#,
        r#"not-json"#,
    ];
    for raw in cases {
        let conn = Connection::open(&path).expect("open raw connection");
        conn.execute(
            "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 700",
            [raw],
        )
        .expect("corrupt attachment json");
        drop(conn);
        let error = store.get(700).expect_err("corrupt metadata rejected");
        assert!(
            matches!(error, StoreError::InvalidData(_)),
            "{raw}: {error:?}"
        );
        let rendered = format!("{error}");
        assert!(!rendered.contains("bad id"), "{rendered}");
        assert!(!rendered.contains("data:image"), "{rendered}");
        assert!(!rendered.contains("AAAA"), "{rendered}");
    }

    let many = (0..MAX_ALBUM_IMAGES + 1)
        .map(|index| format!(r#"{{"kind":"image","file_id":"file-{index}","mime":"image/png"}}"#))
        .collect::<Vec<_>>()
        .join(",");
    let too_many = format!(r#"{{"version":2,"attachments":[{many}]}}"#);
    let conn = Connection::open(&path).expect("open raw connection");
    conn.execute(
        "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 700",
        [too_many],
    )
    .expect("write over-limit metadata");
    drop(conn);
    assert!(matches!(store.get(700), Err(StoreError::InvalidData(_))));

    let over_total = r#"{"version":2,"attachments":[
        {"kind":"image","file_id":"file-a","mime":"image/png","file_size":8388608},
        {"kind":"image","file_id":"file-b","mime":"image/png","file_size":8388608},
        {"kind":"image","file_id":"file-c","mime":"image/png","file_size":8388608},
        {"kind":"image","file_id":"file-d","mime":"image/png","file_size":8388608}
    ]}"#;
    let conn = Connection::open(&path).expect("open raw connection");
    conn.execute(
        "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 700",
        [over_total],
    )
    .expect("write over-total metadata");
    drop(conn);
    assert!(matches!(store.get(700), Err(StoreError::InvalidData(_))));

    // Overlong raw JSON is rejected without panicking.
    let overlong = "a".repeat(70 * 1024);
    let conn = Connection::open(&path).expect("open raw connection");
    conn.execute(
        "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 700",
        [overlong],
    )
    .expect("write overlong metadata");
    drop(conn);
    assert!(matches!(store.get(700), Err(StoreError::InvalidData(_))));
}

fn sample_voice_attachment() -> VoiceAttachment {
    VoiceAttachment {
        file_id: "secret-voice-file-id".to_owned(),
        file_size: Some(8192),
        duration_secs: 17,
    }
}

#[test]
fn voice_attachment_metadata_round_trips_through_inbox_pending_and_queued_with_restart() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let voice = sample_voice_attachment();
    let media = vec![MediaAttachment::Voice(voice.clone())];
    let accepted = accepted_with_attachment(
        520,
        Some("voice caption"),
        MessageAttachment::Voice(voice.clone()),
    );
    let new_entry = NewInboxEntry::from_accepted(&accepted, RECEIVED_AT);
    assert_eq!(new_entry.attachments, media);
    let new_debug = format!("{new_entry:?}");
    for secret in ["secret-voice-file-id", "voice caption"] {
        assert!(!new_debug.contains(secret), "leak {secret}: {new_debug}");
    }

    let pending_key = "efefefefefefefefefefefefefefefef";
    let queued_id = "msg_voice_queued_1";
    {
        let store = Store::open(&path).expect("open store");
        assert!(store.insert_received(&new_entry).expect("insert inbox"));
        let stored_inbox = store.get(520).expect("get inbox").expect("row");
        assert_eq!(stored_inbox.attachments, media);
        assert_eq!(stored_inbox.text.as_deref(), Some("voice caption"));
        assert_eq!(
            raw_attachment_json(&path, "inbox", "update_id", 520),
            Some(
                r#"{"version":2,"attachments":[{"kind":"voice","file_id":"secret-voice-file-id","mime":"audio/ogg","file_size":8192,"duration_secs":17}]}"#
                    .to_owned()
            )
        );
        let inbox_debug = format!("{stored_inbox:?}");
        assert!(
            !inbox_debug.contains("secret-voice-file-id"),
            "{inbox_debug}"
        );

        let pending = store
            .create_pending_action(&NewPendingAction {
                key: pending_key.to_owned(),
                kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
                chat_id: CHAT_ID,
                from_id: ALLOWED_ID,
                session_id: None,
                prompt_text: "voice caption".to_owned(),
                message_id: None,
                permission: None,
                form_id: None,
                attachments: media.clone(),
                created_at: 1_000,
                expires_at: 5_000,
            })
            .expect("create pending voice action");
        assert_eq!(pending.attachments, media);
        assert!(!format!("{pending:?}").contains("secret-voice-file-id"));

        let queued = store
            .enqueue_prompt(&NewQueuedPrompt {
                chat_id: CHAT_ID,
                session_id: "ses_voice_existing".to_owned(),
                prompt_text: "voice caption".to_owned(),
                prompt_message_id: queued_id.to_owned(),
                priority: 0,
                created_at: 1_000,
                attachments: media.clone(),
            })
            .expect("enqueue voice prompt");
        assert_eq!(queued.attachments, media);
        assert!(!format!("{queued:?}").contains("secret-voice-file-id"));

        // Oversized-but-valid metadata up to 1 GiB is retained for pre-download refusal.
        let oversized = VoiceAttachment {
            file_id: "oversized-voice".to_owned(),
            file_size: Some(MAX_VOICE_ATTACHMENT_BYTES + 1),
            duration_secs: 30,
        };
        let oversized_entry = NewInboxEntry {
            update_id: 521,
            from_id: ALLOWED_ID,
            chat_id: CHAT_ID,
            text: None,
            message_date: MESSAGE_DATE,
            received_at: RECEIVED_AT,
            attachments: vec![MediaAttachment::Voice(oversized.clone())],
        };
        assert!(
            store
                .insert_received(&oversized_entry)
                .expect("insert oversized voice metadata")
        );
        assert_eq!(
            store.get(521).expect("get").expect("row").attachments,
            vec![MediaAttachment::Voice(oversized)]
        );
    }

    let store = Store::open(&path).expect("reopen store");
    assert_eq!(
        store.get(520).expect("inbox").expect("row").attachments,
        media
    );
    assert_eq!(
        store
            .get_pending_action(pending_key)
            .expect("pending lookup")
            .expect("pending row")
            .attachments,
        media
    );
    let listed = store
        .list_queued_prompts("ses_voice_existing")
        .expect("list queued");
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].attachments, media);
    let dequeued = store
        .dequeue_next_prompt("ses_voice_existing")
        .expect("dequeue")
        .expect("queued row");
    assert_eq!(dequeued.prompt_message_id, queued_id);
    assert_eq!(dequeued.attachments, media);
    assert_eq!(SCHEMA_VERSION, 10);

    let conn = Connection::open(&path).expect("open raw connection");
    for table in ["inbox", "pending_actions", "queued_prompts"] {
        let mut statement = conn
            .prepare(&format!(
                "SELECT attachment_json FROM {table} WHERE attachment_json IS NOT NULL"
            ))
            .expect("prepare metadata scan");
        let rows = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query metadata scan");
        for raw in rows {
            let raw = raw.expect("metadata row");
            let lower = raw.to_ascii_lowercase();
            assert!(!lower.contains("data:"), "{table}: {raw}");
            assert!(!lower.contains("base64"), "{table}: {raw}");
            assert!(!lower.contains("transcript"), "{table}: {raw}");
            assert!(!lower.contains("oggs"), "{table}: {raw}");
        }
    }
}

#[test]
fn invalid_voice_attachment_metadata_is_rejected_on_write_and_read() {
    let store = Store::open_in_memory().expect("open store");
    let base = sample_voice_attachment();
    let invalid = [
        VoiceAttachment {
            file_id: "data:audio/ogg;base64,AAAA".to_owned(),
            ..base.clone()
        },
        VoiceAttachment {
            file_id: "bad id".to_owned(),
            ..base.clone()
        },
        VoiceAttachment {
            file_id: "valid".to_owned(),
            file_size: Some(0),
            duration_secs: 10,
        },
        VoiceAttachment {
            file_id: "valid".to_owned(),
            file_size: Some(MAX_VOICE_REPORTED_FILE_SIZE + 1),
            duration_secs: 10,
        },
        VoiceAttachment {
            file_id: "valid".to_owned(),
            file_size: None,
            duration_secs: 0,
        },
        VoiceAttachment {
            file_id: "valid".to_owned(),
            file_size: None,
            duration_secs: 301,
        },
    ];
    for candidate in invalid {
        let error = store
            .insert_received(&NewInboxEntry {
                update_id: 620,
                from_id: ALLOWED_ID,
                chat_id: CHAT_ID,
                text: Some("caption".to_owned()),
                message_date: MESSAGE_DATE,
                received_at: RECEIVED_AT,
                attachments: vec![MediaAttachment::Voice(candidate)],
            })
            .expect_err("invalid voice metadata rejected on write");
        assert!(matches!(error, StoreError::InvalidInput(_)), "{error:?}");
    }

    // Voice and PDF cannot be combined or used in multi-item lists.
    for mixed in [
        vec![
            MediaAttachment::Voice(base.clone()),
            MediaAttachment::Image(sample_image_attachment()),
        ],
        vec![
            MediaAttachment::Voice(base.clone()),
            MediaAttachment::Voice(base.clone()),
        ],
        vec![
            MediaAttachment::Voice(base.clone()),
            MediaAttachment::Pdf(PdfAttachment {
                file_id: "pdf".to_owned(),
                file_size: None,
                file_name: None,
            }),
        ],
    ] {
        let error = store
            .insert_received(&NewInboxEntry {
                update_id: 621,
                from_id: ALLOWED_ID,
                chat_id: CHAT_ID,
                text: Some("caption".to_owned()),
                message_date: MESSAGE_DATE,
                received_at: RECEIVED_AT,
                attachments: mixed,
            })
            .expect_err("mixed voice metadata rejected");
        assert!(matches!(error, StoreError::InvalidInput(_)), "{error:?}");
    }

    // Corrupt stored voice metadata (and durations on image/pdf) fail as
    // InvalidData without echoing content.
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    let store = Store::open(&path).expect("open store");
    store
        .insert_received(&entry(622, Some("text"), RECEIVED_AT))
        .expect("insert");
    let valid_voice_json =
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":30}"#;
    let cases = [
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg"}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":0}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":301}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/mpeg","duration_secs":30}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":30,"file_size":0}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":30,"file_size":1073741825}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":30,"file_name":"voice.ogg"}"#.to_owned(),
        r#"{"kind":"voice","file_id":"bad id","mime":"audio/ogg","duration_secs":30}"#.to_owned(),
        r#"{"kind":"voice","file_id":"data:audio/ogg;base64,AAAA","mime":"audio/ogg","duration_secs":30}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":30,"transcript":"secret"}"#.to_owned(),
        r#"{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":30,"base64":"AAAA"}"#.to_owned(),
        r#"{"version":2,"attachments":[{"kind":"voice","file_id":"ok","mime":"audio/ogg","duration_secs":30},{"kind":"image","file_id":"img","mime":"image/png"}]}"#.to_owned(),
        r#"{"version":2,"attachments":[{"kind":"image","file_id":"img","mime":"image/png","duration_secs":5}]}"#.to_owned(),
        r#"{"kind":"pdf","file_id":"ok","mime":"application/pdf","duration_secs":5}"#.to_owned(),
    ];
    for raw in cases {
        let conn = Connection::open(&path).expect("open raw connection");
        conn.execute(
            "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 622",
            [raw.as_str()],
        )
        .expect("write corrupt voice metadata");
        drop(conn);
        let error = store.get(622).expect_err("corrupt voice metadata rejected");
        assert!(
            matches!(error, StoreError::InvalidData(_)),
            "{raw}: {error:?}"
        );
        let rendered = format!("{error}");
        assert!(!rendered.contains("base64"), "{rendered}");
        assert!(!rendered.contains("secret"), "{rendered}");
        assert!(!rendered.contains("transcript"), "{rendered}");
    }

    let conn = Connection::open(&path).expect("open raw connection");
    conn.execute(
        "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 622",
        [valid_voice_json],
    )
    .expect("restore valid voice metadata");
    drop(conn);
    assert_eq!(
        store.get(622).expect("get").expect("row").attachments,
        vec![MediaAttachment::Voice(VoiceAttachment {
            file_id: "ok".to_owned(),
            file_size: None,
            duration_secs: 30,
        })]
    );
    assert_eq!(VOICE_MIME, "audio/ogg");
}
