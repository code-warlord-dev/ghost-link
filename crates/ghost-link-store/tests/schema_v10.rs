use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use ghost_link_store::{
    ChatMode, PRE_V10_BACKUP_SUFFIX, RUNTIME_STATE_CLEAN_SHUTDOWN, SCHEMA_VERSION, Store,
    StoreError, pre_v10_backup_path,
};
use rusqlite::{Connection, OpenFlags, params};
use tempfile::tempdir;

const CHAT_ID: i64 = 123_456_789;
const OTHER_CHAT_ID: i64 = 987_654_321;
const FROM_ID: i64 = 123_456_789;
const MESSAGE_DATE: i64 = 1_767_000_000;
const STALE_KEY: &str = "0123456789abcdef0123456789abcdef";

const LEGACY_IMAGE_JSON: &str = r#"{"kind":"image","file_id":"file_legacy","mime":"image/png","file_size":1024,"file_name":"shot.png"}"#;
const V2_IMAGE_ALBUM_JSON: &str = r#"{"version":2,"attachments":[{"kind":"image","file_id":"file_album_1","mime":"image/jpeg"},{"kind":"image","file_id":"file_album_2","mime":"image/png","file_size":2048,"file_name":"second.png"}]}"#;
const V2_PDF_JSON: &str = r#"{"version":2,"attachments":[{"kind":"pdf","file_id":"file_pdf","mime":"application/pdf","file_size":4096,"file_name":"doc.pdf"}]}"#;
const V2_VOICE_JSON: &str = r#"{"version":2,"attachments":[{"kind":"voice","file_id":"file_voice","mime":"audio/ogg","duration_secs":12}]}"#;

fn create_v9_database(path: &Path) {
    {
        let store = Store::open(path).expect("create base database before reverting to v9");
        drop(store);
    }
    let conn = Connection::open(path).expect("open raw database for v9 fixture");
    conn.execute_batch(
        "DROP TABLE bridge_cursors;
         DROP TABLE session_aliases;
         DROP TABLE chat_settings;",
    )
    .expect("drop v10 tables for v9 fixture");
    conn.execute(
        "INSERT INTO chat_state (chat_id, session_id, updated_at, project_name)
         VALUES (?1, 'ses_v9_existing', 100, 'ghostlink')",
        [CHAT_ID],
    )
    .expect("insert chat_state");
    for (update_id, attachment) in [
        (1001_i64, LEGACY_IMAGE_JSON),
        (1002_i64, V2_IMAGE_ALBUM_JSON),
        (1003_i64, V2_PDF_JSON),
    ] {
        conn.execute(
            "INSERT INTO inbox (
                 update_id, from_id, chat_id, message_text, message_date, status,
                 received_at, updated_at, attachment_json
             ) VALUES (?1, ?2, ?3, 'legacy v9 inbox text', ?4, 'done', 100, 110, ?5)",
            params![update_id, FROM_ID, CHAT_ID, MESSAGE_DATE, attachment],
        )
        .expect("insert inbox row");
    }
    conn.execute(
        "INSERT INTO runs (
             chat_id, session_id, prompt_message_id, status, created_at, updated_at
         ) VALUES (?1, 'ses_v9_existing', 'msg_v9', 'done', 100, 110)",
        [CHAT_ID],
    )
    .expect("insert run");
    conn.execute(
        "INSERT INTO pending_actions (
             key, kind, chat_id, from_id, session_id, prompt_text, created_at,
             expires_at, consumed_at, message_id, permission_request_id,
             permission_action, permission_resources, permission_save, form_id,
             attachment_json
         ) VALUES (?1, 'stale_message', ?2, ?3, NULL, 'legacy stale prompt',
                   100, 500, NULL, 77, NULL, NULL, NULL, NULL, NULL, ?4)",
        params![STALE_KEY, CHAT_ID, FROM_ID, LEGACY_IMAGE_JSON],
    )
    .expect("insert pending action");
    conn.execute(
        "INSERT INTO pending_forms (
             form_id, session_id, chat_id, from_id, title, fields_json,
             current_field, answers_json, status, created_at, expires_at,
             settled_at, message_id
         ) VALUES ('frm_v9', 'ses_v9_existing', ?1, ?2, 'Legacy form',
                   '[]', 0, '{}', 'active', 100, 500, NULL, NULL)",
        params![CHAT_ID, FROM_ID],
    )
    .expect("insert pending form");
    conn.execute(
        "INSERT INTO queued_prompts (
             chat_id, session_id, prompt_text, prompt_message_id, priority,
             created_at, attachment_json
         ) VALUES (?1, 'ses_v9_existing', 'legacy queued prompt', 'msg_queued_v9',
                   0, 100, ?2)",
        params![CHAT_ID, V2_VOICE_JSON],
    )
    .expect("insert queued prompt");
    conn.execute(
        "INSERT INTO outbox (
             chat_id, kind, payload, fallback_payload, parse_mode, filename,
             caption, purpose, run_id, dedupe_key, status, attempts,
             next_attempt_at, created_at, updated_at, sent_message_id,
             last_error_kind
         ) VALUES (?1, 'text', ?2, NULL, NULL, NULL, NULL, 'notification',
                   NULL, 'legacy-v9-dedupe', 'pending', 0, 1000, 1000, 1000, NULL, NULL)",
        params![CHAT_ID, b"legacy outbox payload".as_slice()],
    )
    .expect("insert outbox");
    conn.execute(
        "INSERT INTO runtime_state (key, value, updated_at)
         VALUES (?1, 1, 50), ('last_poll_at', 123, 60)",
        [RUNTIME_STATE_CLEAN_SHUTDOWN],
    )
    .expect("insert runtime_state");
    conn.pragma_update(None, "user_version", 9_i64)
        .expect("set v9 user_version");
}

fn read_only(path: &Path) -> Connection {
    Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .expect("open database read-only")
}

fn raw_version(path: &Path) -> i64 {
    read_only(path)
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read user_version")
}

fn raw_tables(path: &Path) -> Vec<String> {
    let conn = read_only(path);
    let mut statement = conn
        .prepare(
            "SELECT name FROM sqlite_master
             WHERE type = 'table' AND name NOT LIKE 'sqlite_%'
             ORDER BY name",
        )
        .expect("prepare table list");
    let rows = statement
        .query_map([], |row| row.get(0))
        .expect("query table list");
    rows.collect::<Result<Vec<String>, _>>()
        .expect("collect table names")
}

fn table_counts(path: &Path) -> BTreeMap<String, i64> {
    let conn = read_only(path);
    let mut counts = BTreeMap::new();
    for table in raw_tables(path) {
        let count: i64 = conn
            .query_row(&format!("SELECT COUNT(*) FROM \"{table}\""), [], |row| {
                row.get(0)
            })
            .expect("count rows");
        counts.insert(table, count);
    }
    counts
}

fn has_v10_tables(path: &Path) -> bool {
    let tables = raw_tables(path);
    ["chat_settings", "session_aliases", "bridge_cursors"]
        .iter()
        .any(|name| tables.iter().any(|table| table == name))
}

fn pragma_is_ok(conn: &Connection, pragma: &str) -> bool {
    let mut statement = conn
        .prepare(&format!("PRAGMA {pragma}"))
        .expect("prepare pragma");
    let mut rows = statement.query([]).expect("query pragma");
    let Some(row) = rows.next().expect("next pragma row") else {
        return false;
    };
    let value: String = row.get(0).expect("pragma value");
    value == "ok" && rows.next().expect("next pragma row").is_none()
}

#[cfg(unix)]
fn assert_mode_0600(path: &Path) {
    use std::os::unix::fs::PermissionsExt;
    let mode = fs::metadata(path)
        .expect("stat backup")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600, "backup must be mode 0600");
}

#[cfg(not(unix))]
fn assert_mode_0600(_path: &Path) {}

fn assert_verified_v9_backup(backup: &Path, expected_counts: &BTreeMap<String, i64>) {
    assert!(backup.exists(), "backup must exist");
    assert_mode_0600(backup);
    let conn = read_only(backup);
    let version: i64 = conn
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .expect("read backup user_version");
    assert_eq!(version, 9);
    assert!(pragma_is_ok(&conn, "quick_check"));
    assert!(pragma_is_ok(&conn, "integrity_check"));
    assert_eq!(&table_counts(backup), expected_counts);
}

#[test]
fn file_backed_v9_migrates_to_v10_with_verified_backup_and_preserved_rows() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    create_v9_database(&path);
    let pre_counts = table_counts(&path);
    let backup = pre_v10_backup_path(&path);
    assert_eq!(
        backup,
        PathBuf::from(format!("{}{}", path.display(), PRE_V10_BACKUP_SUFFIX))
    );
    assert!(!backup.exists());

    let store = Store::open(&path).expect("migrate v9 to v10");
    assert_eq!(SCHEMA_VERSION, 10);

    assert_verified_v9_backup(&backup, &pre_counts);

    let inbox = store.list_all().expect("list inbox");
    assert_eq!(inbox.len(), 3);
    assert_eq!(inbox[0].text.as_deref(), Some("legacy v9 inbox text"));
    assert_eq!(inbox[0].attachments.len(), 1);
    assert_eq!(inbox[1].attachments.len(), 2);
    assert_eq!(inbox[2].attachments.len(), 1);
    assert_eq!(
        store.get_session(CHAT_ID).expect("session"),
        Some("ses_v9_existing".to_owned())
    );
    assert_eq!(
        store.get_project(CHAT_ID).expect("project"),
        Some("ghostlink".to_owned())
    );
    let run = store.get_run(1).expect("run").expect("run exists");
    assert_eq!(run.session_id, "ses_v9_existing");
    let stale = store
        .get_pending_action(STALE_KEY)
        .expect("pending lookup")
        .expect("pending action preserved");
    assert_eq!(stale.prompt_text, "legacy stale prompt");
    assert_eq!(stale.attachments.len(), 1);
    assert_eq!(store.list_active_forms().expect("forms").len(), 1);
    let queued = store
        .list_queued_prompts("ses_v9_existing")
        .expect("queued list");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].attachments.len(), 1);
    let outbox = store.list_outbox().expect("outbox");
    assert_eq!(outbox.len(), 1);
    assert_eq!(
        outbox[0].payload.as_deref(),
        Some(b"legacy outbox payload".as_slice())
    );
    assert_eq!(
        store
            .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
            .expect("runtime state"),
        Some(1)
    );

    assert_eq!(
        store.get_mode(CHAT_ID).expect("default mode"),
        ChatMode::Pult
    );
    assert!(store.list_aliases(CHAT_ID).expect("aliases").is_empty());
    assert_eq!(
        store
            .get_cursor(CHAT_ID, "ses_v9_existing")
            .expect("cursor"),
        None
    );
    store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_v9_existing", "work")
        .expect("alias usable after migration");
    store
        .upsert_cursor(CHAT_ID, "ses_v9_existing", Some("msg_cursor_1"), Some(1234))
        .expect("cursor usable after migration");
    store
        .set_mode(CHAT_ID, ChatMode::Bridge)
        .expect("mode usable after migration");
    drop(store);

    assert_eq!(raw_version(&path), 10);
    let tables = raw_tables(&path);
    for name in ["chat_settings", "session_aliases", "bridge_cursors"] {
        assert!(tables.contains(&name.to_owned()), "missing {name}");
    }
    assert_eq!(raw_version(&backup), 9);

    let reopened = Store::open(&path).expect("reopen already-v10 database");
    assert_eq!(reopened.list_all().expect("inbox after reopen").len(), 3);
    assert_eq!(
        reopened.get_mode(CHAT_ID).expect("mode persisted"),
        ChatMode::Bridge
    );
    assert_eq!(
        reopened
            .resolve_alias(CHAT_ID, "ghostlink", "work")
            .expect("resolve persisted alias"),
        Some("ses_v9_existing".to_owned())
    );
    assert_eq!(
        reopened
            .get_cursor(CHAT_ID, "ses_v9_existing")
            .expect("cursor persisted")
            .expect("cursor row")
            .last_message_id
            .as_deref(),
        Some("msg_cursor_1")
    );
    drop(reopened);
    assert_eq!(raw_version(&backup), 9);
}

#[test]
fn fresh_and_already_v10_databases_do_not_require_or_touch_backup() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("fresh.db");
    let backup = pre_v10_backup_path(&path);

    let store = Store::open(&path).expect("create fresh database");
    assert_eq!(raw_version(&path), SCHEMA_VERSION);
    assert_eq!(store.get_mode(CHAT_ID).expect("default"), ChatMode::Pult);
    assert!(!backup.exists(), "fresh database must not create a backup");
    drop(store);

    // An already-v10 database ignores any existing pre-v10 backup path.
    fs::write(&backup, b"not a sqlite backup").expect("write junk backup");
    let store = Store::open(&path).expect("reopen already-v10 database");
    drop(store);
    assert_eq!(
        fs::read(&backup).expect("read junk backup"),
        b"not a sqlite backup"
    );

    let memory = Store::open_in_memory().expect("open in-memory store");
    assert_eq!(memory.get_mode(CHAT_ID).expect("default"), ChatMode::Pult);
}

#[test]
fn existing_valid_backup_is_verified_and_reused() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("ghost-link.db");
    create_v9_database(&path);
    let backup = pre_v10_backup_path(&path);
    fs::copy(&path, &backup).expect("copy valid v9 backup");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&backup, fs::Permissions::from_mode(0o600))
            .expect("restrict backup permissions");
    }
    let before_bytes = fs::read(&backup).expect("read backup bytes");
    #[cfg(unix)]
    let before_inode = {
        use std::os::unix::fs::MetadataExt;
        fs::metadata(&backup).expect("stat backup").ino()
    };

    let store = Store::open(&path).expect("migrate using existing valid backup");
    drop(store);
    assert_eq!(raw_version(&path), 10);
    assert_eq!(raw_version(&backup), 9);
    assert_eq!(
        fs::read(&backup).expect("read backup bytes after migration"),
        before_bytes
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let after_inode = fs::metadata(&backup).expect("stat backup").ino();
        assert_eq!(after_inode, before_inode, "valid backup must be reused");
    }
    assert_mode_0600(&backup);
}

#[test]
fn invalid_existing_backup_is_refused_without_migrating() {
    let dir = tempdir().expect("create tempdir");
    let cases = ["corrupt", "schema mismatch", "row counts mismatch"];
    for (index, case) in cases.iter().enumerate() {
        let path = dir.path().join(format!("invalid-backup-{index}.db"));
        create_v9_database(&path);
        let backup = pre_v10_backup_path(&path);
        match *case {
            "corrupt" => {
                fs::write(&backup, b"not a sqlite database SECRET_BACKUP_MARKER")
                    .expect("write corrupt backup");
            }
            "schema mismatch" => {
                fs::copy(&path, &backup).expect("copy v9 backup");
                let conn = Connection::open(&backup).expect("open backup raw");
                conn.pragma_update(None, "user_version", 8_i64)
                    .expect("mark backup as v8");
            }
            "row counts mismatch" => {
                fs::copy(&path, &backup).expect("copy v9 backup");
                let conn = Connection::open(&backup).expect("open backup raw");
                conn.execute("DELETE FROM runtime_state WHERE key = 'last_poll_at'", [])
                    .expect("remove one backup row");
            }
            _ => unreachable!(),
        }
        let before_bytes = fs::read(&backup).expect("read invalid backup");
        let error = Store::open(&path)
            .err()
            .expect("invalid backup must block migration");
        assert!(
            matches!(error, StoreError::MigrationBackup(_)),
            "{case}: {error:?}"
        );
        let rendered = format!("{error}");
        assert!(!rendered.contains("SECRET_BACKUP_MARKER"), "{rendered}");
        assert_eq!(raw_version(&path), 9, "{case}");
        assert!(!has_v10_tables(&path), "{case}");
        assert_eq!(
            fs::read(&backup).expect("read invalid backup after failure"),
            before_bytes,
            "{case}: invalid backup must not be replaced"
        );
    }
}

#[test]
fn post_migration_attachment_failure_rolls_back_to_v9_and_keeps_backup() {
    let dir = tempdir().expect("create tempdir");
    for (index, table) in ["inbox", "pending_actions", "queued_prompts"]
        .iter()
        .enumerate()
    {
        let path = dir.path().join(format!("rollback-{index}.db"));
        create_v9_database(&path);
        let pre_counts = table_counts(&path);
        let marker = "SECRET_MIGRATION_MARKER";
        let corrupt = format!(
            r#"{{"version":2,"attachments":[{{"kind":"image","file_id":"bad id {marker}","mime":"image/png"}}]}}"#
        );
        let conn = Connection::open(&path).expect("open raw database");
        match *table {
            "inbox" => {
                conn.execute(
                    "UPDATE inbox SET attachment_json = ?1 WHERE update_id = 1001",
                    [corrupt.as_str()],
                )
                .expect("corrupt inbox attachment");
            }
            "pending_actions" => {
                conn.execute(
                    "UPDATE pending_actions SET attachment_json = ?1 WHERE key = ?2",
                    params![corrupt.as_str(), STALE_KEY],
                )
                .expect("corrupt pending attachment");
            }
            "queued_prompts" => {
                conn.execute(
                    "UPDATE queued_prompts SET attachment_json = ?1
                     WHERE prompt_message_id = 'msg_queued_v9'",
                    [corrupt.as_str()],
                )
                .expect("corrupt queued attachment");
            }
            _ => unreachable!(),
        }
        drop(conn);

        let error = Store::open(&path)
            .err()
            .expect("corrupt legacy metadata must abort migration");
        assert!(
            matches!(error, StoreError::MigrationVerification(_)),
            "{table}: {error:?}"
        );
        let rendered = format!("{error}");
        assert!(!rendered.contains(marker), "{table}: {rendered}");
        assert!(!rendered.contains("base64"), "{table}: {rendered}");
        assert_eq!(raw_version(&path), 9, "{table}");
        assert!(!has_v10_tables(&path), "{table}");
        assert_eq!(table_counts(&path), pre_counts, "{table}");
        let backup = pre_v10_backup_path(&path);
        assert_verified_v9_backup(&backup, &pre_counts);
    }
}

#[test]
fn migration_conflict_and_backup_path_failure_leave_v9_intact() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("conflict.db");
    create_v9_database(&path);
    {
        let conn = Connection::open(&path).expect("open raw database");
        conn.execute_batch(
            "CREATE TABLE chat_settings (
                 chat_id INTEGER PRIMARY KEY,
                 mode TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );",
        )
        .expect("pre-create conflicting table");
    }
    let pre_counts = table_counts(&path);
    let error = Store::open(&path)
        .err()
        .expect("conflicting table must fail migration");
    assert!(matches!(error, StoreError::Initialize(_)), "{error:?}");
    assert_eq!(raw_version(&path), 9);
    assert!(!raw_tables(&path).contains(&"session_aliases".to_owned()));
    assert!(!raw_tables(&path).contains(&"bridge_cursors".to_owned()));
    assert_verified_v9_backup(&pre_v10_backup_path(&path), &pre_counts);

    let blocked_path = dir.path().join("blocked.db");
    create_v9_database(&blocked_path);
    let backup_dir = pre_v10_backup_path(&blocked_path);
    fs::create_dir(&backup_dir).expect("create directory at backup path");
    let error = Store::open(&blocked_path)
        .err()
        .expect("backup path directory must block migration");
    assert!(matches!(error, StoreError::MigrationBackup(_)), "{error:?}");
    assert_eq!(raw_version(&blocked_path), 9);
    assert!(!has_v10_tables(&blocked_path));
    assert!(backup_dir.is_dir());
}

#[test]
fn chat_modes_default_to_pult_upsert_and_reject_invalid_values() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("modes.db");
    let store = Store::open(&path).expect("open store");

    assert_eq!(ChatMode::default(), ChatMode::Pult);
    assert_eq!(ChatMode::Pult.as_str(), "pult");
    assert_eq!(ChatMode::Bridge.as_str(), "bridge");
    assert_eq!(ChatMode::parse("pult").expect("parse pult"), ChatMode::Pult);
    assert_eq!(
        ChatMode::parse("bridge").expect("parse bridge"),
        ChatMode::Bridge
    );
    for invalid in ["", "Pult", "BRIDGE", "pult ", "other"] {
        assert!(matches!(
            ChatMode::parse(invalid),
            Err(StoreError::InvalidData(_))
        ));
    }

    assert_eq!(
        store.get_mode(CHAT_ID).expect("missing mode"),
        ChatMode::Pult
    );
    for invalid_chat in [0_i64, -1] {
        assert!(matches!(
            store.get_mode(invalid_chat),
            Err(StoreError::InvalidInput(_))
        ));
        assert!(matches!(
            store.set_mode(invalid_chat, ChatMode::Bridge),
            Err(StoreError::InvalidInput(_))
        ));
    }

    let conn = Connection::open(&path).expect("open raw connection");
    conn.execute(
        "INSERT INTO chat_settings (chat_id, updated_at) VALUES (55, 0)",
        [],
    )
    .expect("insert default row");
    assert_eq!(store.get_mode(55).expect("default mode"), ChatMode::Pult);
    let check_error = conn
        .execute(
            "UPDATE chat_settings SET mode = 'invalid' WHERE chat_id = 55",
            [],
        )
        .expect_err("CHECK must reject invalid mode");
    assert!(check_error.to_string().contains("CHECK constraint failed"));

    conn.execute(
        "UPDATE chat_settings SET updated_at = 1 WHERE chat_id = ?1",
        [CHAT_ID],
    )
    .expect("seed timestamp");
    store
        .set_mode(CHAT_ID, ChatMode::Bridge)
        .expect("set bridge mode");
    assert_eq!(
        store.get_mode(CHAT_ID).expect("bridge mode"),
        ChatMode::Bridge
    );
    let (mode, updated_at): (String, i64) = conn
        .query_row(
            "SELECT mode, updated_at FROM chat_settings WHERE chat_id = ?1",
            [CHAT_ID],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("read mode row");
    assert_eq!(mode, "bridge");
    assert!(updated_at > 1, "set_mode must refresh updated_at");
    store
        .set_mode(CHAT_ID, ChatMode::Pult)
        .expect("set pult mode");
    assert_eq!(store.get_mode(CHAT_ID).expect("pult mode"), ChatMode::Pult);

    conn.execute_batch(
        "PRAGMA ignore_check_constraints = ON;
         UPDATE chat_settings SET mode = 'corrupt-mode' WHERE chat_id = 55;",
    )
    .expect("inject corrupt stored mode");
    let error = store
        .get_mode(55)
        .expect_err("corrupt stored mode rejected");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");
    assert!(!format!("{error}").contains("corrupt-mode"));
}

#[test]
fn aliases_validate_scope_persist_replace_and_isolate() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("aliases.db");
    let store = Store::open(&path).expect("open store");

    for invalid_chat in [0_i64, -1] {
        assert!(matches!(
            store.list_aliases(invalid_chat),
            Err(StoreError::InvalidInput(_))
        ));
        assert!(matches!(
            store.upsert_alias(invalid_chat, "ghostlink", "ses_one", "work"),
            Err(StoreError::InvalidInput(_))
        ));
    }

    let max_alias = "a".repeat(32);
    let valid_aliases = ["a", "0", "work", "my_alias-1", max_alias.as_str()];
    for (index, alias) in valid_aliases.iter().enumerate() {
        let session_id = format!("ses_valid_{index}");
        let stored = store
            .upsert_alias(CHAT_ID, "ghostlink", &session_id, alias)
            .expect("valid alias accepted");
        assert!(stored.id > 0);
        assert!(stored.created_at >= 0);
        assert_eq!(
            store
                .resolve_alias(CHAT_ID, "ghostlink", alias)
                .expect("resolve alias"),
            Some(session_id)
        );
    }
    let too_long_alias = "a".repeat(33);
    for invalid_alias in [
        "",
        "-bad",
        "_bad",
        "Upper",
        "dot.name",
        "space name",
        "slash/name",
        "colon:name",
        "control\nname",
        "é",
        too_long_alias.as_str(),
    ] {
        assert!(
            matches!(
                store.upsert_alias(CHAT_ID, "ghostlink", "ses_invalid", invalid_alias),
                Err(StoreError::InvalidInput(_))
            ),
            "alias {invalid_alias:?} must be rejected"
        );
    }
    let too_long_project = "p".repeat(65);
    for invalid_project in [
        "",
        " ",
        "has space",
        "has/slash",
        "has\\backslash",
        "../traversal",
        ".hidden",
        "a..b",
        "control\u{7}",
        too_long_project.as_str(),
    ] {
        assert!(
            matches!(
                store.upsert_alias(CHAT_ID, invalid_project, "ses_project", "project-test"),
                Err(StoreError::InvalidInput(_))
            ),
            "project {invalid_project:?} must be rejected"
        );
    }
    let too_long_session = "s".repeat(200);
    for invalid_session in [
        "",
        " ",
        "has space",
        "has/slash",
        "has..dots",
        "é",
        too_long_session.as_str(),
    ] {
        assert!(
            matches!(
                store.upsert_alias(CHAT_ID, "ghostlink", invalid_session, "session-test"),
                Err(StoreError::InvalidInput(_))
            ),
            "session {invalid_session:?} must be rejected"
        );
    }
    assert!(matches!(
        store.resolve_alias(CHAT_ID, "ghostlink", "UPPER"),
        Err(StoreError::InvalidInput(_))
    ));

    // Idempotent tuple preserves row identity and timestamp.
    let first = store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_one", "main")
        .expect("create alias");
    let second = store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_one", "main")
        .expect("idempotent alias");
    assert_eq!(first, second);

    // Replacing the alias for the same session updates only the alias. Use the
    // short alias that does not collide with any valid_aliases entry.
    let replaced = store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_one", "renamed")
        .expect("replace session alias");
    assert_eq!(replaced.id, first.id);
    assert_eq!(replaced.created_at, first.created_at);
    assert_eq!(replaced.alias, "renamed");
    assert_eq!(
        store
            .resolve_alias(CHAT_ID, "ghostlink", "main")
            .expect("old alias lookup"),
        None
    );
    assert_eq!(
        store
            .resolve_alias(CHAT_ID, "ghostlink", "renamed")
            .expect("new alias lookup"),
        Some("ses_one".to_owned())
    );

    // Collision with another session in the same chat (same or other project).
    store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_two", "taken")
        .expect("create second session alias");
    let collision = store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_three", "taken")
        .expect_err("alias collision must fail");
    assert!(matches!(collision, StoreError::InvalidInput(_)));
    let cross_project_collision = store
        .upsert_alias(CHAT_ID, "other-project", "ses_three", "taken")
        .expect_err("cross-project alias collision must fail");
    assert!(matches!(
        cross_project_collision,
        StoreError::InvalidInput(_)
    ));
    let cross_project_move = store
        .upsert_alias(CHAT_ID, "other-project", "ses_two", "moved")
        .expect_err("cross-project session move must fail");
    assert!(matches!(cross_project_move, StoreError::InvalidInput(_)));
    assert_eq!(
        store
            .resolve_alias(CHAT_ID, "other-project", "taken")
            .expect("other project lookup"),
        None
    );

    // Cross-project resolution is isolated, and other chats may reuse alias names.
    let other_chat = store
        .upsert_alias(OTHER_CHAT_ID, "ghostlink", "ses_other_chat", "renamed")
        .expect("same alias in other chat");
    assert_eq!(other_chat.chat_id, OTHER_CHAT_ID);
    assert_eq!(
        store
            .resolve_alias(OTHER_CHAT_ID, "ghostlink", "renamed")
            .expect("other chat resolve"),
        Some("ses_other_chat".to_owned())
    );
    assert_eq!(
        store
            .resolve_alias(CHAT_ID, "ghostlink", "renamed")
            .expect("original chat resolve"),
        Some("ses_one".to_owned())
    );
    assert_eq!(
        store
            .resolve_alias(OTHER_CHAT_ID, "other-project", "renamed")
            .expect("wrong project resolve"),
        None
    );

    // Listing is sorted by alias and isolated per chat.
    let listed = store.list_aliases(CHAT_ID).expect("list aliases");
    let mut expected_aliases: Vec<String> = listed.iter().map(|row| row.alias.clone()).collect();
    let mut sorted_aliases = expected_aliases.clone();
    sorted_aliases.sort();
    assert_eq!(expected_aliases, sorted_aliases);
    expected_aliases.dedup();
    assert_eq!(expected_aliases.len(), listed.len());
    assert!(listed.iter().all(|row| row.chat_id == CHAT_ID));
    assert!(
        listed
            .iter()
            .any(|row| row.session_id == "ses_one" && row.alias == "renamed")
    );
    assert!(
        store
            .list_aliases(OTHER_CHAT_ID)
            .expect("list other chat")
            .iter()
            .all(|row| row.chat_id == OTHER_CHAT_ID)
    );

    // Delete by alias and by session.
    assert!(
        store
            .delete_alias(CHAT_ID, "renamed")
            .expect("delete by alias")
    );
    assert!(
        !store
            .delete_alias(CHAT_ID, "renamed")
            .expect("delete missing alias")
    );
    assert_eq!(
        store
            .resolve_alias(CHAT_ID, "ghostlink", "renamed")
            .expect("resolve deleted alias"),
        None
    );
    assert_eq!(
        store
            .resolve_alias(OTHER_CHAT_ID, "ghostlink", "renamed")
            .expect("other chat alias remains"),
        Some("ses_other_chat".to_owned())
    );
    assert!(
        store
            .delete_alias(OTHER_CHAT_ID, "renamed")
            .expect("delete other chat alias")
    );
    assert_eq!(
        store
            .resolve_alias(OTHER_CHAT_ID, "ghostlink", "renamed")
            .expect("other chat alias deleted"),
        None
    );
    // Create an explicit alias for the other chat and delete it by session.
    store
        .upsert_alias(
            OTHER_CHAT_ID,
            "ghostlink",
            "ses_other_session",
            "by-session",
        )
        .expect("alias for delete by session");
    assert!(
        store
            .delete_alias_for_session(OTHER_CHAT_ID, "ses_other_session")
            .expect("delete by session")
    );
    assert!(
        !store
            .delete_alias_for_session(OTHER_CHAT_ID, "ses_other_session")
            .expect("delete missing session alias")
    );
    let wrapped = store
        .set_alias(CHAT_ID, "ghostlink", "ses_wrapped", "wrapped")
        .expect("set_alias wrapper");
    assert_eq!(wrapped.alias, "wrapped");
}

#[test]
fn corrupt_alias_rows_are_rejected_without_echoing_values() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("corrupt-alias.db");
    let store = Store::open(&path).expect("open store");
    store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_corrupt", "work")
        .expect("create alias");
    let conn = Connection::open(&path).expect("open raw connection");
    let marker = "SECRET_ALIAS_MARKER";
    let corrupt_project = format!("bad/{marker}");
    conn.execute(
        "UPDATE session_aliases SET project_name = ?1 WHERE alias = 'work'",
        [corrupt_project.as_str()],
    )
    .expect("inject corrupt project");
    let error = store
        .list_aliases(CHAT_ID)
        .expect_err("corrupt alias row rejected");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");
    assert!(!format!("{error}").contains(marker));

    let corrupt_session = format!("bad/{marker}");
    conn.execute(
        "UPDATE session_aliases SET project_name = 'ghostlink', session_id = ?1
         WHERE alias = 'work'",
        [corrupt_session.as_str()],
    )
    .expect("inject corrupt session");
    let error = store
        .resolve_alias(CHAT_ID, "ghostlink", "work")
        .expect_err("corrupt stored alias session rejected");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");
    assert!(!format!("{error}").contains(marker));
}

#[test]
fn cursors_upsert_isolate_reset_and_reject_invalid_inputs() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("cursors.db");
    let store = Store::open(&path).expect("open store");
    let session = "ses_cursor";

    assert_eq!(store.get_cursor(CHAT_ID, session).expect("missing"), None);
    assert_eq!(
        store
            .get_cursor(CHAT_ID, "ses_other")
            .expect("other missing"),
        None
    );
    for invalid_chat in [0_i64, -1] {
        assert!(matches!(
            store.get_cursor(invalid_chat, session),
            Err(StoreError::InvalidInput(_))
        ));
        assert!(matches!(
            store.upsert_cursor(invalid_chat, session, None, None),
            Err(StoreError::InvalidInput(_))
        ));
    }
    let too_long_session = "s".repeat(200);
    for invalid_session in [
        "",
        " ",
        "bad/session",
        "bad session",
        "é",
        too_long_session.as_str(),
    ] {
        assert!(matches!(
            store.upsert_cursor(CHAT_ID, invalid_session, None, None),
            Err(StoreError::InvalidInput(_))
        ));
    }
    let too_long_message_id = "m".repeat(256);
    for invalid_message_id in [
        "",
        " ",
        "has space",
        "line\nbreak",
        too_long_message_id.as_str(),
    ] {
        assert!(matches!(
            store.upsert_cursor(CHAT_ID, session, Some(invalid_message_id), None),
            Err(StoreError::InvalidInput(_))
        ));
    }
    assert!(matches!(
        store.upsert_cursor(CHAT_ID, session, Some("msg_ok"), Some(-1)),
        Err(StoreError::InvalidInput(_))
    ));

    let created = store
        .upsert_cursor(CHAT_ID, session, Some("msg_1"), Some(0))
        .expect("create cursor");
    assert_eq!(created.chat_id, CHAT_ID);
    assert_eq!(created.session_id, session);
    assert_eq!(created.last_message_id.as_deref(), Some("msg_1"));
    assert_eq!(created.last_created, Some(0));
    assert!(created.updated_at >= 0);
    assert_eq!(
        store.get_cursor(CHAT_ID, session).expect("get cursor"),
        Some(created.clone())
    );

    let updated = store
        .upsert_cursor(CHAT_ID, session, Some("msg_2"), Some(1_700_000_000))
        .expect("update cursor");
    assert_eq!(updated.last_message_id.as_deref(), Some("msg_2"));
    assert_eq!(updated.last_created, Some(1_700_000_000));
    assert_eq!(
        store.get_cursor(CHAT_ID, session).expect("get updated"),
        Some(updated.clone())
    );
    let cleared = store
        .upsert_cursor(CHAT_ID, session, None, None)
        .expect("clear cursor values");
    assert_eq!(cleared.last_message_id, None);
    assert_eq!(cleared.last_created, None);
    assert_eq!(
        store.get_cursor(CHAT_ID, session).expect("get cleared"),
        Some(cleared.clone())
    );

    // Same session in another chat and another session in the same chat are isolated.
    let other_chat_cursor = store
        .upsert_cursor(OTHER_CHAT_ID, session, Some("msg_chat_2"), Some(5))
        .expect("other chat cursor");
    assert_eq!(
        store.get_cursor(CHAT_ID, session).expect("chat 1 cursor"),
        Some(cleared.clone())
    );
    assert_eq!(
        store
            .get_cursor(OTHER_CHAT_ID, session)
            .expect("chat 2 cursor"),
        Some(other_chat_cursor)
    );
    assert_eq!(
        store
            .get_cursor(CHAT_ID, "ses_cursor_other")
            .expect("other session missing"),
        None
    );
    store
        .upsert_cursor(CHAT_ID, "ses_cursor_other", Some("msg_ses_2"), Some(6))
        .expect("other session cursor");
    assert_eq!(
        store
            .get_cursor(CHAT_ID, "ses_cursor_other")
            .expect("other session cursor present")
            .expect("row")
            .last_message_id
            .as_deref(),
        Some("msg_ses_2")
    );
    assert_eq!(
        store
            .get_cursor(CHAT_ID, session)
            .expect("original cursor intact"),
        Some(cleared.clone())
    );

    // set_cursor wrapper, delete_cursor and reset_cursor.
    let wrapped = store
        .set_cursor(CHAT_ID, "ses_wrapped", Some("msg_wrap"), Some(9))
        .expect("set_cursor wrapper");
    assert_eq!(wrapped.last_message_id.as_deref(), Some("msg_wrap"));
    assert!(
        store
            .delete_cursor(CHAT_ID, "ses_wrapped")
            .expect("delete cursor")
    );
    assert!(
        !store
            .delete_cursor(CHAT_ID, "ses_wrapped")
            .expect("delete missing cursor")
    );
    assert_eq!(
        store
            .get_cursor(CHAT_ID, "ses_wrapped")
            .expect("deleted cursor lookup"),
        None
    );
    assert!(
        store
            .reset_cursor(OTHER_CHAT_ID, session)
            .expect("reset cursor")
    );
    assert_eq!(
        store
            .get_cursor(OTHER_CHAT_ID, session)
            .expect("reset cursor lookup"),
        None
    );
    assert!(
        !store
            .reset_cursor(OTHER_CHAT_ID, session)
            .expect("reset missing cursor")
    );
}

#[test]
fn corrupt_cursor_rows_are_rejected_without_echoing_values() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("corrupt-cursor.db");
    let store = Store::open(&path).expect("open store");
    store
        .upsert_cursor(CHAT_ID, "ses_corrupt", Some("msg_good"), Some(10))
        .expect("create cursor");
    let conn = Connection::open(&path).expect("open raw connection");
    let marker = "SECRET_CURSOR_MARKER";

    conn.execute(
        "UPDATE bridge_cursors SET last_created = -1 WHERE session_id = 'ses_corrupt'",
        [],
    )
    .expect("inject negative timestamp");
    let error = store
        .get_cursor(CHAT_ID, "ses_corrupt")
        .expect_err("negative timestamp rejected");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");

    let corrupt_message_id = format!("bad\n{marker}");
    conn.execute(
        "UPDATE bridge_cursors SET last_created = 10, last_message_id = ?1
         WHERE session_id = 'ses_corrupt'",
        [corrupt_message_id.as_str()],
    )
    .expect("inject invalid message id");
    let error = store
        .get_cursor(CHAT_ID, "ses_corrupt")
        .expect_err("control message id rejected");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");
    assert!(!format!("{error}").contains(marker));

    let overlong_message_id = "m".repeat(256);
    conn.execute(
        "UPDATE bridge_cursors SET last_message_id = ?1 WHERE session_id = 'ses_corrupt'",
        [overlong_message_id.as_str()],
    )
    .expect("inject overlong message id");
    let error = store
        .get_cursor(CHAT_ID, "ses_corrupt")
        .expect_err("overlong message id rejected");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");

    conn.execute(
        "UPDATE bridge_cursors SET last_message_id = 'msg_good', updated_at = -5
         WHERE session_id = 'ses_corrupt'",
        [],
    )
    .expect("inject negative updated_at");
    let error = store
        .get_cursor(CHAT_ID, "ses_corrupt")
        .expect_err("negative updated_at rejected");
    assert!(matches!(error, StoreError::InvalidData(_)), "{error:?}");
}

#[test]
fn schema_v10_tables_store_only_safe_metadata() {
    let dir = tempdir().expect("create tempdir");
    let path = dir.path().join("metadata.db");
    let store = Store::open(&path).expect("open store");
    store.set_mode(CHAT_ID, ChatMode::Bridge).expect("set mode");
    store
        .upsert_alias(CHAT_ID, "ghostlink", "ses_safe", "work")
        .expect("set alias");
    store
        .upsert_cursor(CHAT_ID, "ses_safe", Some("msg_safe"), Some(42))
        .expect("set cursor");

    let conn = Connection::open(&path).expect("open raw connection");
    for (table, columns) in [
        ("chat_settings", vec!["chat_id", "mode", "updated_at"]),
        (
            "session_aliases",
            vec![
                "id",
                "chat_id",
                "project_name",
                "session_id",
                "alias",
                "created_at",
            ],
        ),
        (
            "bridge_cursors",
            vec![
                "chat_id",
                "session_id",
                "last_message_id",
                "last_created",
                "updated_at",
            ],
        ),
    ] {
        let actual: Vec<String> = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .expect("prepare table_info")
            .query_map([], |row| row.get(1))
            .expect("query table_info")
            .collect::<Result<_, _>>()
            .expect("collect columns");
        assert_eq!(actual, columns, "{table} columns");
    }

    let unique_constraints: Vec<i64> = conn
        .prepare("PRAGMA index_list(session_aliases)")
        .expect("prepare index_list")
        .query_map([], |row| row.get(2))
        .expect("query index_list")
        .collect::<Result<_, _>>()
        .expect("collect index uniqueness");
    assert!(
        unique_constraints
            .iter()
            .filter(|unique| **unique == 1)
            .count()
            >= 2
    );

    let alias = store.list_aliases(CHAT_ID).expect("list aliases");
    assert_eq!(alias.len(), 1);
    assert_eq!(alias[0].project_name, "ghostlink");
    assert_eq!(alias[0].session_id, "ses_safe");
    assert_eq!(alias[0].alias, "work");
    let alias_debug = format!("{:?}", alias[0]);
    assert!(!alias_debug.contains("base64"));
    assert!(!alias_debug.contains("data:"));
    let cursor = store
        .get_cursor(CHAT_ID, "ses_safe")
        .expect("get cursor")
        .expect("cursor row");
    let cursor_debug = format!("{cursor:?}");
    assert!(!cursor_debug.contains("base64"));
    assert!(!cursor_debug.contains("data:"));

    let raw_rows: Vec<(String, String, String)> = conn
        .prepare(
            "SELECT mode, (SELECT project_name FROM session_aliases LIMIT 1),
                    (SELECT last_message_id FROM bridge_cursors LIMIT 1)
             FROM chat_settings LIMIT 1",
        )
        .expect("prepare metadata scan")
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("query metadata scan")
        .collect::<Result<_, _>>()
        .expect("collect metadata scan");
    assert_eq!(raw_rows.len(), 1);
    let combined = format!("{:?}", raw_rows[0]);
    for forbidden in ["base64", "data:", "/", "\\", "SECRET", "message_text"] {
        assert!(!combined.contains(forbidden), "{combined}");
    }
}
