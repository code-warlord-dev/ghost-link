use std::fs;

use ghost_link_core::{Admission, ChatKind, MessageUpdate, admit_update};
use ghost_link_store::{InboxEntry, InboxStatus, NewInboxEntry, SCHEMA_VERSION, Store, StoreError};
use rusqlite::Connection;
use tempfile::tempdir;

const ALLOWED_ID: u64 = 123_456_789;
const CHAT_ID: i64 = 123_456_789;
const MESSAGE_DATE: i64 = 1_767_000_000;
const RECEIVED_AT: i64 = 1_767_000_100;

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
    assert_eq!(version, 1);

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
                supported: 1
            }
        ),
        "unexpected error: {error:?}"
    );
    assert!(error.to_string().contains("999"), "{error}");
    assert!(error.to_string().contains("1"), "{error}");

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
