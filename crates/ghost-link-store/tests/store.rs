use std::fs;

use ghost_link_core::{Admission, ChatKind, MessageUpdate, RunStatus, admit_update};
use ghost_link_store::{
    InboxEntry, InboxStatus, NewInboxEntry, NewPendingAction, NewQueuedPrompt,
    PENDING_ACTION_KIND_BUSY_CHOICE, PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM,
    PENDING_ACTION_KIND_PERMISSION_CHOICE, PendingPermission, QueuedPrompt, RunRecord,
    SCHEMA_VERSION, Store, StoreError, TakePendingAction, is_permission_action_kind,
};
use rusqlite::{Connection, params};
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
        from_id: Some(ALLOWED_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date: MESSAGE_DATE,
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
    assert_eq!(version, 4);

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
            "chat_state",
            "inbox",
            "pending_actions",
            "queued_prompts",
            "runs"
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
    assert_eq!(version, 4);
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
    assert_eq!(version, 4);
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
    assert_eq!(version, 4);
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
        created_at: 1_600,
        expires_at: 2_000,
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
