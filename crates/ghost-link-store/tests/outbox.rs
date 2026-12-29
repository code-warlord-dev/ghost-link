use ghost_link_store::{
    NewOutboxMessage, OutboxCounts, OutboxItem, OutboxKind, OutboxPurpose, OutboxRunState,
    OutboxStatus, Store, StoreError,
};

const CHAT_A: i64 = 123_456_789;
const CHAT_B: i64 = 987_654_321;

fn text(chat_id: i64, body: &str, created_at: i64) -> NewOutboxMessage {
    NewOutboxMessage::text(chat_id, body, created_at)
}

fn html(chat_id: i64, body: &str, fallback: &str, created_at: i64) -> NewOutboxMessage {
    NewOutboxMessage::html(chat_id, body, fallback, created_at)
}

fn document(
    chat_id: i64,
    bytes: &[u8],
    filename: &str,
    caption: Option<&str>,
    fallback: Option<&str>,
    created_at: i64,
) -> NewOutboxMessage {
    NewOutboxMessage::document(
        chat_id,
        filename,
        bytes.to_vec(),
        caption,
        fallback,
        created_at,
    )
}

fn assert_debug_redacted(item: &OutboxItem, secrets: &[&str]) {
    let debug = format!("{item:?}");
    assert!(debug.contains("OutboxItem"), "{debug}");
    assert!(debug.contains("payload"), "{debug}");
    for secret in secrets {
        assert!(!debug.contains(secret), "debug leaked {secret}: {debug}");
    }
}

#[test]
fn enqueue_dedupe_batch_and_multi_chat_fifo_order() {
    let store = Store::open_in_memory().expect("open store");
    let first = text(CHAT_A, "first secret body", 1_000).with_dedupe_key("reply:one");
    let second = text(CHAT_B, "second secret body", 2_000);
    let results = store
        .enqueue_outbox_batch(&[first.clone(), second.clone()])
        .expect("batch enqueue");
    assert_eq!(results.len(), 2);
    assert!(results[0].inserted && results[1].inserted);
    assert_eq!(results[0].item.id, 1);
    assert_eq!(results[1].item.id, 2);
    assert_eq!(
        results[0].item.payload.as_deref(),
        Some(b"first secret body".as_slice())
    );
    assert_eq!(results[0].item.status, OutboxStatus::Pending);
    assert_eq!(results[0].item.attempts, 0);
    assert_eq!(results[0].item.next_attempt_at, 1_000);

    let duplicate = store
        .enqueue_outbox(
            &text(CHAT_B, "different duplicate content", 3_000).with_dedupe_key("reply:one"),
        )
        .expect("dedupe enqueue");
    assert!(!duplicate.inserted);
    assert_eq!(duplicate.item.id, 1);
    assert_eq!(duplicate.item.chat_id, CHAT_A);
    assert_eq!(
        duplicate.item.payload.as_deref(),
        Some(b"first secret body".as_slice())
    );
    assert_eq!(store.list_outbox().expect("list").len(), 2);

    let mixed = store
        .enqueue_outbox_batch(&[
            text(CHAT_A, "ignored duplicate", 3_000).with_dedupe_key("reply:one"),
            text(CHAT_B, "third message", 3_000),
        ])
        .expect("batch dedupe");
    assert!(!mixed[0].inserted);
    assert_eq!(mixed[0].item.id, 1);
    assert!(mixed[1].inserted);
    assert!(mixed[1].item.id > duplicate.item.id);
    let third_id = mixed[1].item.id;

    let claimed = store
        .claim_next_outbox_due(1_500)
        .expect("claim")
        .expect("due");
    assert_eq!(claimed.id, 1);
    assert_eq!(claimed.chat_id, CHAT_A);
    assert_eq!(claimed.status, OutboxStatus::Sending);
    assert_eq!(claimed.attempts, 1);
    assert_eq!(claimed.updated_at, 1_500);
    assert!(
        store
            .claim_next_outbox_due(2_000)
            .expect("no overlap")
            .is_none()
    );
    assert_eq!(store.next_pending_outbox_due_at().expect("due probe"), None);

    assert!(store.mark_outbox_done(1, None, 1_700).expect("done"));
    // Strict global FIFO: item 2 is due at 2000, item 3 at 3000.
    assert!(
        store
            .claim_next_outbox_due(1_999)
            .expect("not due")
            .is_none()
    );
    let second_claimed = store
        .claim_next_outbox_due(2_000)
        .expect("claim")
        .expect("due");
    assert_eq!(second_claimed.id, 2);
    assert_eq!(second_claimed.chat_id, CHAT_B);
    assert!(store.mark_outbox_done(2, Some(77), 2_100).expect("done"));
    let third_claimed = store
        .claim_next_outbox_due(3_000)
        .expect("claim")
        .expect("due");
    assert_eq!(third_claimed.id, third_id);
    assert!(store.mark_outbox_done(third_id, None, 3_100).expect("done"));

    let counts = store.outbox_counts().expect("counts");
    assert_eq!(
        counts,
        OutboxCounts {
            pending: 0,
            sending: 0,
            done: 3,
            failed: 0,
            superseded: 0,
        }
    );
}

#[test]
fn retry_scrubs_terminal_rows_and_recovers_interrupted_sends() {
    let store = Store::open_in_memory().expect("open store");
    let first = store
        .enqueue_outbox(&text(CHAT_A, "retry secret payload", 1_000).with_dedupe_key("retry:1"))
        .expect("enqueue")
        .item;
    let claimed = store
        .claim_next_outbox_due(1_000)
        .expect("claim")
        .expect("due");
    assert_eq!(claimed.attempts, 1);
    assert!(
        store
            .claim_next_outbox_due(1_100)
            .expect("overlap check")
            .is_none()
    );

    assert!(
        store
            .reschedule_outbox_retry(first.id, 2_000, 1_100, "network_error")
            .expect("reschedule")
    );
    let retried = store
        .get_outbox_item(first.id)
        .expect("get")
        .expect("exists");
    assert_eq!(retried.status, OutboxStatus::Pending);
    assert_eq!(retried.attempts, 1);
    assert_eq!(retried.next_attempt_at, 2_000);
    assert_eq!(retried.last_error_kind.as_deref(), Some("network_error"));
    assert_eq!(
        retried.payload.as_deref(),
        Some(b"retry secret payload".as_slice())
    );
    assert!(store.claim_next_outbox_due(1_999).expect("early").is_none());

    let claimed_again = store
        .claim_next_outbox_due(2_000)
        .expect("claim")
        .expect("due");
    assert_eq!(claimed_again.attempts, 2);
    assert!(
        store
            .mark_outbox_done(first.id, Some(42), 2_100)
            .expect("done")
    );
    let done = store
        .get_outbox_item(first.id)
        .expect("get")
        .expect("exists");
    assert_eq!(done.status, OutboxStatus::Done);
    assert_eq!(done.sent_message_id, Some(42));
    assert_eq!(done.dedupe_key.as_deref(), Some("retry:1"));
    assert_eq!(done.attempts, 2);
    assert!(done.payload.is_none());
    assert!(done.fallback_payload.is_none());
    assert!(done.parse_mode.is_none());
    assert!(done.filename.is_none());
    assert!(done.caption.is_none());
    assert_debug_redacted(&done, &["retry secret payload"]);

    let failed_item = store
        .enqueue_outbox(&text(CHAT_A, "failed secret payload", 3_000).with_dedupe_key("fail:1"))
        .expect("enqueue")
        .item;
    let _ = store
        .claim_next_outbox_due(3_000)
        .expect("claim")
        .expect("due");
    assert!(
        store
            .mark_outbox_failed(failed_item.id, "api_bad_request", 3_100)
            .expect("fail")
    );
    let failed = store
        .get_outbox_item(failed_item.id)
        .expect("get")
        .expect("exists");
    assert_eq!(failed.status, OutboxStatus::Failed);
    assert_eq!(failed.last_error_kind.as_deref(), Some("api_bad_request"));
    assert_eq!(failed.dedupe_key.as_deref(), Some("fail:1"));
    assert!(failed.payload.is_none());
    assert_debug_redacted(&failed, &["failed secret payload"]);

    // Terminal scrubbing is enforced at the schema level too.
    let connection = {
        // Use a temporary file so the raw connection can inspect the same DB.
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("outbox.db");
        {
            let disk_store = Store::open(&path).expect("open file store");
            let item = disk_store
                .enqueue_outbox(&text(CHAT_A, "terminal check", 1_000))
                .expect("enqueue")
                .item;
            let _ = disk_store
                .claim_next_outbox_due(1_000)
                .expect("claim")
                .expect("due");
            assert!(
                disk_store
                    .mark_outbox_failed(item.id, "api_error", 1_100)
                    .expect("fail")
            );
        }
        rusqlite::Connection::open(&path).expect("open raw")
    };
    let error = connection
        .execute("UPDATE outbox SET payload = X'00' WHERE id = 1", [])
        .expect_err("terminal row must reject payload");
    assert!(
        error.to_string().contains("CHECK constraint failed"),
        "{error}"
    );
    drop(connection);

    let interrupted = store
        .enqueue_outbox(&text(CHAT_B, "interrupted secret", 4_000))
        .expect("enqueue")
        .item;
    let _ = store
        .claim_next_outbox_due(4_000)
        .expect("claim")
        .expect("due");
    assert_eq!(store.reset_sending_outbox(5_000).expect("recover"), 1);
    let recovered = store
        .get_outbox_item(interrupted.id)
        .expect("get")
        .expect("exists");
    assert_eq!(recovered.status, OutboxStatus::Pending);
    assert_eq!(recovered.attempts, 1);
    assert_eq!(recovered.next_attempt_at, 5_000);
    assert_eq!(recovered.last_error_kind.as_deref(), Some("interrupted"));
    assert_eq!(
        recovered.payload.as_deref(),
        Some(b"interrupted secret".as_slice())
    );
    let reclaim = store
        .claim_next_outbox_due(5_000)
        .expect("claim")
        .expect("due");
    assert_eq!(reclaim.id, interrupted.id);
    assert_eq!(reclaim.attempts, 2);
    assert_eq!(store.reset_sending_outbox(6_000).expect("recover again"), 1);
    assert_eq!(
        store
            .reset_sending_outbox(6_100)
            .expect("nothing to recover"),
        0
    );
}

#[test]
fn html_fallback_converts_current_and_later_final_answer_chunks() {
    let store = Store::open_in_memory().expect("open store");
    let run_id = 7;
    let messages = vec![
        html(CHAT_A, "<b>bold</b>", "**bold**", 1_000).as_final_answer(run_id, "final:7:chunk:0"),
        html(CHAT_A, "<i>second</i>", "*second*", 1_000).as_final_answer(run_id, "final:7:chunk:1"),
        html(CHAT_B, "<b>other</b>", "**other**", 1_000).with_dedupe_key("other"),
    ];
    let results = store.enqueue_outbox_batch(&messages).expect("enqueue");
    let first_id = results[0].item.id;
    let second_id = results[1].item.id;
    let other_id = results[2].item.id;

    assert!(
        store
            .fallback_outbox_html_to_plain(999, 1_500)
            .expect("missing")
            .eq(&false)
    );
    let _ = store
        .claim_next_outbox_due(1_000)
        .expect("claim")
        .expect("due");
    assert!(
        store
            .fallback_outbox_html_to_plain(first_id, 1_500)
            .expect("fallback")
    );

    let first = store
        .get_outbox_item(first_id)
        .expect("get")
        .expect("exists");
    assert_eq!(first.kind, OutboxKind::Text);
    assert_eq!(first.status, OutboxStatus::Pending);
    assert_eq!(first.payload.as_deref(), Some(b"**bold**".as_slice()));
    assert!(first.fallback_payload.is_none());
    assert!(first.parse_mode.is_none());
    assert_eq!(
        first.last_error_kind.as_deref(),
        Some("html_parse_rejected")
    );
    assert_eq!(first.next_attempt_at, 1_500);
    assert_eq!(first.attempts, 1);

    let second = store
        .get_outbox_item(second_id)
        .expect("get")
        .expect("exists");
    assert_eq!(second.kind, OutboxKind::Text);
    assert_eq!(second.status, OutboxStatus::Pending);
    assert_eq!(second.payload.as_deref(), Some(b"*second*".as_slice()));
    assert!(second.fallback_payload.is_none());
    assert!(second.parse_mode.is_none());
    assert_eq!(
        second.last_error_kind.as_deref(),
        Some("html_plain_fallback")
    );

    let other = store
        .get_outbox_item(other_id)
        .expect("get")
        .expect("exists");
    assert_eq!(other.kind, OutboxKind::Html);
    assert_eq!(other.payload.as_deref(), Some(b"<b>other</b>".as_slice()));
    assert!(other.fallback_payload.is_some());

    assert!(
        store
            .fallback_outbox_html_to_plain(first_id, 1_600)
            .expect("not sending")
            .eq(&false)
    );
    let reclaimed = store
        .claim_next_outbox_due(1_500)
        .expect("claim")
        .expect("due");
    assert_eq!(reclaimed.id, first_id);
    assert_eq!(reclaimed.kind, OutboxKind::Text);
    assert_eq!(reclaimed.attempts, 2);
    assert!(reclaimed.fallback_payload.is_none());
    assert!(store.mark_outbox_done(first_id, None, 1_700).expect("done"));
    let state = store.outbox_run_state(run_id).expect("run state");
    assert_eq!(
        state,
        OutboxRunState {
            pending: 1,
            sending: 0,
            done: 1,
            failed: 0,
            superseded: 0,
        }
    );
}

#[test]
fn document_supersede_is_atomic_and_scrubs_document_payload() {
    let store = Store::open_in_memory().expect("open store");
    let run_id = 9;
    let doc = store
        .enqueue_outbox(
            &document(
                CHAT_A,
                b"# Long secret document",
                "ghostlink-response.md",
                Some("secret caption"),
                Some("# Long secret document"),
                1_000,
            )
            .as_final_answer(run_id, "final:9:document"),
        )
        .expect("enqueue document")
        .item;
    let _ = store
        .claim_next_outbox_due(1_000)
        .expect("claim")
        .expect("due");

    // Invalid fallback chunks fail validation before the document is changed.
    assert!(matches!(
        store.supersede_outbox_document(doc.id, &[], 1_500),
        Err(StoreError::InvalidInput(_))
    ));
    let after_invalid = store.get_outbox_item(doc.id).expect("get").expect("exists");
    assert_eq!(after_invalid.status, OutboxStatus::Sending);
    assert_eq!(
        after_invalid.payload.as_deref(),
        Some(b"# Long secret document".as_slice())
    );

    let chunks = vec![
        html(CHAT_A, "<b>Long</b>", "**Long**", 1_500).as_final_answer(run_id, "final:9:chunk:0"),
        text(CHAT_A, "secret document", 1_500).as_final_answer(run_id, "final:9:chunk:1"),
    ];
    let inserted = store
        .supersede_outbox_document(doc.id, &chunks, 1_500)
        .expect("supersede")
        .expect("was sending document");
    assert_eq!(inserted.len(), 2);
    assert!(inserted[0].inserted && inserted[1].inserted);

    let old = store.get_outbox_item(doc.id).expect("get").expect("exists");
    assert_eq!(old.status, OutboxStatus::Superseded);
    assert_eq!(old.last_error_kind.as_deref(), Some("document_fallback"));
    assert!(old.payload.is_none());
    assert!(old.fallback_payload.is_none());
    assert!(old.filename.is_none());
    assert!(old.caption.is_none());
    assert_debug_redacted(
        &old,
        &[
            "Long secret document",
            "ghostlink-response.md",
            "secret caption",
        ],
    );
    assert!(
        store
            .supersede_outbox_document(doc.id, &chunks, 1_600)
            .expect("second supersede")
            .is_none()
    );

    let state = store.outbox_run_state(run_id).expect("state");
    assert_eq!(
        state,
        OutboxRunState {
            pending: 2,
            sending: 0,
            done: 0,
            failed: 0,
            superseded: 1,
        }
    );

    let notice = store
        .enqueue_outbox(&text(CHAT_A, "run notice", 1_600).as_run_notice(run_id, "run-notice:9:0"))
        .expect("notice")
        .item;
    assert_eq!(notice.purpose, OutboxPurpose::RunNotice);
    assert_eq!(
        store.active_outbox_count_for_run(run_id).expect("active"),
        3
    );

    // Final-answer aggregate ignores run notices; active count includes them.
    let first_chunk = store
        .claim_next_outbox_due(1_500)
        .expect("claim")
        .expect("chunk");
    assert!(
        store
            .mark_outbox_done(first_chunk.id, Some(101), 1_700)
            .expect("done")
    );
    let second_chunk = store
        .claim_next_outbox_due(1_500)
        .expect("claim")
        .expect("chunk");
    assert!(
        store
            .mark_outbox_done(second_chunk.id, None, 1_800)
            .expect("done")
    );
    let state = store.outbox_run_state(run_id).expect("state");
    assert_eq!(state.pending, 0);
    assert_eq!(state.done, 2);
    assert_eq!(state.superseded, 1);
    assert_eq!(
        store.active_outbox_count_for_run(run_id).expect("active"),
        1
    );
    let notice_claimed = store
        .claim_next_outbox_due(1_600)
        .expect("claim")
        .expect("notice");
    assert_eq!(notice_claimed.id, notice.id);
    assert!(
        store
            .mark_outbox_done(notice.id, None, 1_900)
            .expect("done")
    );
    assert_eq!(
        store.active_outbox_count_for_run(run_id).expect("active"),
        0
    );
}

#[test]
fn validation_is_bounded_and_debug_never_leaks_content() {
    let payload_value = "sample payload text";
    let fallback_value = "sample fallback text";
    let caption_value = "sample caption text";
    let filename_value = "sample-response-file.txt";
    let message = NewOutboxMessage {
        chat_id: CHAT_A,
        kind: OutboxKind::Html,
        payload: payload_value.as_bytes().to_vec(),
        fallback_payload: Some(fallback_value.as_bytes().to_vec()),
        parse_mode: Some("HTML".to_owned()),
        filename: None,
        caption: None,
        purpose: OutboxPurpose::Notification,
        run_id: None,
        dedupe_key: Some("dedupe:sample".to_owned()),
        created_at: 1_000,
    };
    let debug = format!("{message:?}");
    assert!(debug.contains("[REDACTED]"), "{debug}");
    for marker in [payload_value, fallback_value] {
        assert!(!debug.contains(marker), "{debug}");
    }
    let doc_message = document(
        CHAT_A,
        payload_value.as_bytes(),
        filename_value,
        Some(caption_value),
        Some(fallback_value),
        1_000,
    );
    let debug = format!("{doc_message:?}");
    for marker in [payload_value, fallback_value, caption_value, filename_value] {
        assert!(!debug.contains(marker), "{debug}");
    }

    let store = Store::open_in_memory().expect("open store");
    let stored = store.enqueue_outbox(&message).expect("enqueue html").item;
    assert_debug_redacted(&stored, &[payload_value, fallback_value]);
    let claimed = store
        .claim_next_outbox_due(1_000)
        .expect("claim")
        .expect("due");
    assert_debug_redacted(&claimed, &[payload_value, fallback_value]);
    assert!(matches!(
        store.reschedule_outbox_retry(claimed.id, 2_000, 1_100, "Bad Error Kind"),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.mark_outbox_done(claimed.id, Some(0), 1_100),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.mark_outbox_failed(claimed.id, "invalid error payload", 1_100),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(
        store
            .mark_outbox_failed(claimed.id, "api_error", 1_100)
            .expect("fail")
    );

    let mut invalid = text(CHAT_A, "payload", 1_000);
    invalid.chat_id = 0;
    assert!(matches!(
        store.enqueue_outbox(&invalid),
        Err(StoreError::InvalidInput(_))
    ));

    assert!(matches!(
        store.enqueue_outbox(&text(CHAT_A, "", 1_000)),
        Err(StoreError::InvalidInput(_))
    ));
    let mut invalid_utf8 = text(CHAT_A, "placeholder", 1_000);
    invalid_utf8.payload = vec![0xFF, 0xFE];
    assert!(matches!(
        store.enqueue_outbox(&invalid_utf8),
        Err(StoreError::InvalidInput(_))
    ));
    let mut invalid_html_utf8 = html(CHAT_A, "<b>ok</b>", "ok", 1_000);
    invalid_html_utf8.fallback_payload = Some(vec![0xFF]);
    assert!(matches!(
        store.enqueue_outbox(&invalid_html_utf8),
        Err(StoreError::InvalidInput(_))
    ));
    let mut bad_html = html(CHAT_A, "<b>x</b>", "x", 1_000);
    bad_html.fallback_payload = None;
    assert!(matches!(
        store.enqueue_outbox(&bad_html),
        Err(StoreError::InvalidInput(_))
    ));
    let mut missing_parse_mode = html(CHAT_A, "<b>x</b>", "x", 1_000);
    missing_parse_mode.parse_mode = None;
    assert!(matches!(
        store.enqueue_outbox(&missing_parse_mode),
        Err(StoreError::InvalidInput(_))
    ));
    let mut missing_filename = document(CHAT_A, b"bytes", "x.md", None, None, 1_000);
    missing_filename.filename = None;
    assert!(matches!(
        store.enqueue_outbox(&missing_filename),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.enqueue_outbox(&document(CHAT_A, b"bytes", "../bad.md", None, None, 1_000)),
        Err(StoreError::InvalidInput(_))
    ));
    let long_caption = "c".repeat(1025);
    assert!(matches!(
        store.enqueue_outbox(&document(
            CHAT_A,
            b"bytes",
            "x.md",
            Some(long_caption.as_str()),
            None,
            1_000
        )),
        Err(StoreError::InvalidInput(_))
    ));
    assert!(matches!(
        store.enqueue_outbox(&document(CHAT_A, b"", "x.md", None, None, 1_000)),
        Err(StoreError::InvalidInput(_))
    ));

    let mut bad_dedupe = text(CHAT_A, "x", 1_000).with_dedupe_key("has space");
    assert!(matches!(
        store.enqueue_outbox(&bad_dedupe),
        Err(StoreError::InvalidInput(_))
    ));
    bad_dedupe = text(CHAT_A, "x", 1_000).with_dedupe_key("k".repeat(257));
    assert!(matches!(
        store.enqueue_outbox(&bad_dedupe),
        Err(StoreError::InvalidInput(_))
    ));

    let mut final_without_run = text(CHAT_A, "x", 1_000);
    final_without_run.purpose = OutboxPurpose::FinalAnswer;
    final_without_run.dedupe_key = Some("final:x".to_owned());
    assert!(matches!(
        store.enqueue_outbox(&final_without_run),
        Err(StoreError::InvalidInput(_))
    ));
    let mut final_without_dedupe = text(CHAT_A, "x", 1_000);
    final_without_dedupe.purpose = OutboxPurpose::FinalAnswer;
    final_without_dedupe.run_id = Some(1);
    assert!(matches!(
        store.enqueue_outbox(&final_without_dedupe),
        Err(StoreError::InvalidInput(_))
    ));
    let mut notice_without_run = text(CHAT_A, "x", 1_000);
    notice_without_run.purpose = OutboxPurpose::RunNotice;
    assert!(matches!(
        store.enqueue_outbox(&notice_without_run),
        Err(StoreError::InvalidInput(_))
    ));
    let mut notification_with_run = text(CHAT_A, "x", 1_000);
    notification_with_run.run_id = Some(1);
    assert!(matches!(
        store.enqueue_outbox(&notification_with_run),
        Err(StoreError::InvalidInput(_))
    ));
    let mut negative_time = text(CHAT_A, "x", 1_000);
    negative_time.created_at = -1;
    assert!(matches!(
        store.enqueue_outbox(&negative_time),
        Err(StoreError::InvalidInput(_))
    ));

    let counts = store.outbox_counts().expect("counts");
    assert_eq!(counts.failed, 1);
    assert_eq!(counts.total(), 1);
}
