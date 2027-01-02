//! Durable outbox delivery, retry, fallback, restart, and privacy tests.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghost_link_core::{
    AcceptedCallback, AcceptedUpdate, Admission, CallbackAdmission, CallbackQueryUpdate, ChatKind,
    MessageUpdate, RunStatus, admit_callback, admit_update,
};
use ghost_link_opencode::ServerEvent;
use ghost_link_store::{
    NewOutboxMessage, NewQueuedPrompt, OutboxKind, OutboxPurpose, OutboxStatus, Store,
};
use serde_json::{Value, json};

use crate::dialogue::{
    Dialogue, FORMATTED_PARSE_MODE, RESPONSE_DOCUMENT_CAPTION, RESPONSE_DOCUMENT_FILENAME,
    START_REPLY, TELEGRAM_ORIGIN_MARKER, lock_store,
};
use crate::format::DOCUMENT_THRESHOLD_UTF16_UNITS;
use crate::outbox::{OutboxBackoff, OutboxProcessReport, OutboxWorker, unix_ms_now};
use crate::test_support::{
    MockOpencode, MockTelegram, TEST_TELEGRAM_TOKEN, success_messages_for_prompt, unix_now_secs,
    wait_for,
};

const OWNER_ID: u64 = 123_456_789;
const CHAT_ID: i64 = 123_456_789;
const MESSAGE_DATE: i64 = 1_767_000_000;
const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";

struct OutboxRig {
    telegram: MockTelegram,
    opencode: MockOpencode,
    store: Arc<Mutex<Store>>,
    dialogue: Arc<Dialogue>,
}

fn build_dialogue(
    telegram: &MockTelegram,
    opencode: &MockOpencode,
    store: Arc<Mutex<Store>>,
) -> Arc<Dialogue> {
    Arc::new(
        Dialogue::new(
            Arc::new(telegram.client()),
            Arc::new(opencode.client()),
            store,
            BTreeMap::from([("ghostlink".to_owned(), PathBuf::from(PROJECT_DIR))]),
            300,
        )
        .with_streaming_throttle(Duration::from_millis(5))
        .with_manual_outbox(),
    )
}

impl OutboxRig {
    async fn new() -> Self {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let dialogue = build_dialogue(&telegram, &opencode, Arc::clone(&store));
        Self {
            telegram,
            opencode,
            store,
            dialogue,
        }
    }

    async fn handle_message(&self, update_id: i64, text: &str) {
        let accepted = accepted_update(update_id, text);
        self.dialogue
            .handle_update(&accepted)
            .await
            .expect("handle update");
    }

    async fn process_at(&self, now_ms: i64) -> OutboxProcessReport {
        self.process_with(now_ms, OutboxBackoff::new(1_000, 300_000), 0.5)
            .await
    }

    async fn process_with(
        &self,
        now_ms: i64,
        backoff: OutboxBackoff,
        jitter: f64,
    ) -> OutboxProcessReport {
        OutboxWorker::new(Arc::clone(&self.dialogue))
            .with_backoff(backoff)
            .with_fixed_jitter(jitter)
            .process_due_at(now_ms)
            .await
            .expect("process outbox")
    }

    fn last_outbox(&self) -> ghost_link_store::OutboxItem {
        lock_store(&self.store)
            .list_outbox()
            .expect("list outbox")
            .last()
            .cloned()
            .expect("outbox item exists")
    }

    fn session(&self) -> String {
        lock_store(&self.store)
            .get_session(CHAT_ID)
            .expect("get session")
            .expect("session exists")
    }

    fn run(&self, id: i64) -> ghost_link_store::RunRecord {
        lock_store(&self.store)
            .get_run(id)
            .expect("get run")
            .expect("run exists")
    }

    async fn complete_with_answer(&self, answer: &str) {
        let session_id = self.session();
        let run = self.run(1);
        let prompt_id = run.prompt_message_id.expect("prompt id");
        self.opencode
            .set_messages(&session_id, messages_with_answer(&prompt_id, answer));
        self.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("success event");
    }
}

fn accepted_update(update_id: i64, text: &str) -> AcceptedUpdate {
    let update = MessageUpdate {
        attachment: None,
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(OWNER_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: Some(text.to_owned()),
        message_date: unix_now_secs(),
    };
    match admit_update(&update, &[OWNER_ID]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("update must be admitted: {reason}"),
    }
}

fn accepted_callback(data: &str) -> AcceptedCallback {
    let query = CallbackQueryUpdate {
        update_id: 99,
        callback_query_id: "cb-outbox".to_owned(),
        from_id: Some(OWNER_ID),
        chat_id: Some(CHAT_ID),
        message_id: Some(1),
        chat_kind: Some(ChatKind::Private),
        data: Some(data.to_owned()),
    };
    match admit_callback(&query, &[OWNER_ID]) {
        CallbackAdmission::Accepted(accepted) => accepted,
        CallbackAdmission::Rejected(reason) => panic!("callback must be admitted: {reason}"),
    }
}

fn messages_with_answer(prompt_id: &str, answer: &str) -> Value {
    json!([
        {
            "id": "msg_idle",
            "type": "idle",
            "outcome": "succeeded"
        },
        {
            "id": "msg_a",
            "type": "assistant",
            "content": [{ "type": "text", "text": answer }],
            "finish": "stop"
        },
        { "id": prompt_id, "type": "user", "text": "prompt" }
    ])
}

fn execution_event(kind: &str, session_id: &str) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_outbox_test",
        "type": kind,
        "data": { "sessionID": session_id }
    }))
    .expect("parse execution event")
}

fn streaming_event(kind: &str, data: Value) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_outbox_stream",
        "type": kind,
        "data": data
    }))
    .expect("parse streaming event")
}

#[tokio::test]
async fn text_reply_is_enqueued_then_delivered_and_scrubbed() {
    let rig = OutboxRig::new().await;
    rig.handle_message(1, "/start").await;

    assert!(
        rig.telegram.sent_non_marker_texts().is_empty(),
        "manual outbox must not send synchronously during enqueue"
    );
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Pending);
    assert_eq!(item.kind, OutboxKind::Text);
    assert_eq!(item.chat_id, CHAT_ID);
    assert_eq!(item.payload.as_deref(), Some(START_REPLY.as_bytes()));
    assert_eq!(item.attempts, 0);

    let now = unix_ms_now();
    let report = rig.process_at(now).await;
    assert_eq!(report.claimed, 1);
    assert_eq!(report.delivered, 1);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![START_REPLY.to_owned()]
    );
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Done);
    assert_eq!(item.attempts, 1);
    assert!(item.payload.is_none());
    assert!(item.fallback_payload.is_none());
    assert_eq!(
        lock_store(&rig.store).outbox_counts().expect("counts").done,
        1
    );
    assert_eq!(rig.process_at(now + 10).await.claimed, 0);
}

#[tokio::test]
async fn network_drop_retries_after_injected_backoff_then_succeeds() {
    let rig = OutboxRig::new().await;
    rig.dialogue
        .send_text(CHAT_ID, "network retry content")
        .await
        .expect("enqueue");
    rig.telegram.drop_next_send();
    let backoff = OutboxBackoff::new(1_000, 5_000);
    let now = unix_ms_now() + 100_000;

    let first = rig.process_with(now, backoff, 1.0).await;
    assert_eq!(first.claimed, 1);
    assert_eq!(first.retried, 1);
    assert_eq!(first.delivered, 0);
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Pending);
    assert_eq!(item.attempts, 1);
    assert_eq!(item.last_error_kind.as_deref(), Some("network_error"));
    assert_eq!(item.next_attempt_at, now + 1_000);
    assert_eq!(
        item.payload.as_deref(),
        Some(b"network retry content".as_slice())
    );
    assert!(rig.telegram.successful_non_marker_messages().is_empty());

    let early = rig.process_with(now + 999, backoff, 1.0).await;
    assert_eq!(early.claimed, 0, "must not retry before next_attempt_at");
    assert!(rig.telegram.successful_non_marker_messages().is_empty());

    let second = rig.process_with(now + 1_000, backoff, 1.0).await;
    assert_eq!(second.delivered, 1);
    let successful = rig.telegram.successful_non_marker_messages();
    assert_eq!(successful.len(), 1);
    assert_eq!(successful[0]["text"], json!("network retry content"));
    assert_eq!(rig.telegram.sent_non_marker_messages().len(), 2);
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Done);
    assert_eq!(item.attempts, 2);
    assert!(item.payload.is_none());
}

#[tokio::test]
async fn repeated_5xx_retries_span_a_ten_minute_outage_with_capped_backoff() {
    let rig = OutboxRig::new().await;
    rig.dialogue
        .send_text(CHAT_ID, "outage content")
        .await
        .expect("enqueue");
    for _ in 0..10 {
        rig.telegram.fail_next_send(500, "Internal Server Error");
    }
    let backoff = OutboxBackoff::new(1_000, 300_000);
    let mut now = unix_ms_now() + 100_000;
    let mut elapsed = 0_i64;
    for attempt in 1..=10_u32 {
        let report = rig.process_with(now, backoff, 1.0).await;
        assert_eq!(report.claimed, 1, "attempt {attempt}");
        assert_eq!(report.retried, 1, "attempt {attempt}");
        let item = rig.last_outbox();
        assert_eq!(item.status, OutboxStatus::Pending);
        assert_eq!(item.attempts, attempt);
        assert_eq!(item.last_error_kind.as_deref(), Some("server_error"));
        let expected_delay = 1_000_u64
            .saturating_mul(1_u64 << (attempt - 1))
            .min(300_000) as i64;
        let delay = item.next_attempt_at - now;
        assert_eq!(delay, expected_delay, "attempt {attempt}");
        assert_eq!(
            rig.process_with(item.next_attempt_at - 1, backoff, 1.0)
                .await
                .claimed,
            0
        );
        now += delay;
        elapsed += delay;
    }
    assert!(
        elapsed >= 600_000,
        "retries should continue across a 10-minute outage, elapsed={elapsed}"
    );
    let final_report = rig.process_with(now, backoff, 1.0).await;
    assert_eq!(final_report.delivered, 1);
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Done);
    assert_eq!(item.attempts, 11);
    assert!(item.payload.is_none());
    assert_eq!(rig.telegram.successful_non_marker_messages().len(), 1);
}

#[tokio::test]
async fn http_429_honors_retry_after_and_uses_backoff_when_missing_or_zero() {
    let rig = OutboxRig::new().await;
    let backoff = OutboxBackoff::new(1_000, 5_000);

    rig.dialogue
        .send_text(CHAT_ID, "rate limited content")
        .await
        .expect("enqueue");
    rig.telegram
        .fail_next_send_with_retry_after(429, "Too Many Requests: retry later", Some(7));
    let now = unix_ms_now() + 100_000;
    let first = rig.process_with(now, backoff, 0.5).await;
    assert_eq!(first.claimed, 1);
    assert_eq!(first.retried, 1);
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Pending);
    assert_eq!(item.attempts, 1);
    assert_eq!(item.last_error_kind.as_deref(), Some("rate_limited"));
    assert_eq!(item.next_attempt_at, now + 7_000);
    assert_eq!(
        rig.process_with(now + 6_999, backoff, 0.5).await.claimed,
        0,
        "retry_after must not be retried earlier"
    );
    let due = rig.process_with(now + 7_000, backoff, 0.5).await;
    assert_eq!(due.delivered, 1);
    assert_eq!(rig.telegram.successful_non_marker_messages().len(), 1);
    assert!(rig.last_outbox().payload.is_none());

    rig.dialogue
        .send_text(CHAT_ID, "missing retry after")
        .await
        .expect("enqueue");
    rig.telegram.fail_next_send(429, "Too Many Requests");
    let missing_now = unix_ms_now() + 200_000;
    let missing = rig.process_with(missing_now, backoff, 1.0).await;
    assert_eq!(missing.retried, 1);
    let item = rig.last_outbox();
    assert_eq!(item.last_error_kind.as_deref(), Some("rate_limited"));
    assert_eq!(item.next_attempt_at, missing_now + 1_000);
    assert_eq!(
        rig.process_with(missing_now + 1_000, backoff, 1.0)
            .await
            .delivered,
        1
    );

    rig.dialogue
        .send_text(CHAT_ID, "zero retry after")
        .await
        .expect("enqueue");
    rig.telegram
        .fail_next_send_with_retry_after(429, "Too Many Requests", Some(0));
    let zero_now = unix_ms_now() + 300_000;
    let zero = rig.process_with(zero_now, backoff, 1.0).await;
    assert_eq!(zero.retried, 1);
    let item = rig.last_outbox();
    assert_eq!(item.next_attempt_at, zero_now + 1_000);
    assert_eq!(
        rig.process_with(zero_now + 1_000, backoff, 1.0)
            .await
            .delivered,
        1
    );
}

#[tokio::test]
async fn final_answer_outbox_gates_done_and_queued_next_prompt_and_reconcile_does_not_duplicate() {
    let rig = OutboxRig::new().await;
    lock_store(&rig.store)
        .set_session(CHAT_ID, "ses_outbox_gates_done")
        .expect("bind session");
    rig.handle_message(1, "hello").await;
    let session_id = rig.session();
    let first_prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            attachments: Vec::new(),
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "queued after final".to_owned(),
            prompt_message_id: "msg_queued_after_final".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue queued prompt");
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.opencode.set_active_sessions(&[]);

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(
        lock_store(&rig.store).active_runs().expect("active").len(),
        1
    );
    let items = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].purpose, OutboxPurpose::FinalAnswer);
    assert_eq!(items[0].run_id, Some(1));
    assert_eq!(items[0].dedupe_key.as_deref(), Some("final:1:chunk:0"));
    assert_eq!(items[0].status, OutboxStatus::Pending);
    assert!(rig.telegram.sent_non_marker_texts().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("queue count"),
        1
    );
    let message_requests = rig
        .opencode
        .requests_matching("GET", |path| {
            path == format!("/api/session/{session_id}/message")
        })
        .len();
    assert_eq!(message_requests, 1);

    // Reconciliation while the answer is pending skips OpenCode and cannot
    // create a duplicate outbox row or start the next prompt early.
    rig.dialogue.reconcile().await.expect("reconcile pending");
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(
        lock_store(&rig.store).list_outbox().expect("outbox").len(),
        1
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("queue count"),
        1
    );
    assert!(rig.telegram.sent_non_marker_texts().is_empty());
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| {
                path == format!("/api/session/{session_id}/message")
            })
            .len(),
        1
    );

    let due = rig.process_at(unix_ms_now()).await;
    assert_eq!(due.delivered, 1);
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.run(2).status, RunStatus::Running);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec!["MOCK_TEXT: hello from mock".to_owned()]
    );
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("queued after final\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(prompts[1].json()["id"], json!("msg_queued_after_final"));
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("queue count"),
        0
    );
    let delivered = rig.last_outbox();
    assert_eq!(delivered.status, OutboxStatus::Done);
    assert!(delivered.payload.is_none());

    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    rig.dialogue.reconcile().await.expect("idle-ish reconcile");
    assert_eq!(rig.telegram.sent_non_marker_texts().len(), 1);
    assert_eq!(
        lock_store(&rig.store).list_outbox().expect("outbox").len(),
        1
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
}

#[tokio::test]
async fn multi_chunk_final_answer_keeps_run_active_until_last_chunk_delivered() {
    let rig = OutboxRig::new().await;
    {
        let store = lock_store(&rig.store);
        store.set_session(CHAT_ID, "ses_chunks").expect("session");
        store
            .create_run(CHAT_ID, "ses_chunks", Some("msg_chunks"), MESSAGE_DATE)
            .expect("run");
        store
            .enqueue_outbox_batch(&[
                NewOutboxMessage::text(CHAT_ID, "first chunk", 1_000)
                    .as_final_answer(1, "final:1:chunk:0"),
                NewOutboxMessage::text(CHAT_ID, "second chunk", 10_000)
                    .as_final_answer(1, "final:1:chunk:1"),
            ])
            .expect("final rows");
    }

    let first = rig.process_at(2_000).await;
    assert_eq!(first.delivered, 1);
    assert_eq!(rig.run(1).status, RunStatus::Running);
    let state = lock_store(&rig.store).outbox_run_state(1).expect("state");
    assert_eq!(state.done, 1);
    assert_eq!(state.pending, 1);
    assert!(rig.telegram.successful_non_marker_messages().len() == 1);

    let second = rig.process_at(10_000).await;
    assert_eq!(second.delivered, 1);
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(
        lock_store(&rig.store)
            .active_runs()
            .expect("active")
            .is_empty()
    );
    let texts: Vec<String> = rig
        .telegram
        .successful_non_marker_messages()
        .into_iter()
        .filter_map(|message| {
            message
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(
        texts,
        vec!["first chunk".to_owned(), "second chunk".to_owned()]
    );
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert!(rows.iter().all(|row| row.payload.is_none()));
    assert!(rows.iter().all(|row| row.status == OutboxStatus::Done));
}

#[tokio::test]
async fn reconcile_finalizes_run_when_final_answer_was_already_done_before_crash() {
    let rig = OutboxRig::new().await;
    {
        let store = lock_store(&rig.store);
        store
            .set_session(CHAT_ID, "ses_done_outbox")
            .expect("session");
        store
            .create_run(CHAT_ID, "ses_done_outbox", Some("msg_done"), MESSAGE_DATE)
            .expect("run");
        let item = store
            .enqueue_outbox(
                &NewOutboxMessage::text(CHAT_ID, "already delivered secret", MESSAGE_DATE)
                    .as_final_answer(1, "final:1:chunk:0"),
            )
            .expect("enqueue final")
            .item;
        let claimed = store
            .claim_next_outbox_due(MESSAGE_DATE)
            .expect("claim")
            .expect("due");
        assert_eq!(claimed.id, item.id);
        assert!(
            store
                .mark_outbox_done(item.id, None, MESSAGE_DATE + 1)
                .expect("done")
        );
    }
    rig.opencode.set_active_sessions(&[]);

    rig.dialogue
        .reconcile()
        .await
        .expect("reconcile crashed run");

    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(
        lock_store(&rig.store)
            .active_runs()
            .expect("active")
            .is_empty()
    );
    assert!(
        rig.telegram.sent_non_marker_texts().is_empty(),
        "must not resend done answer"
    );
    assert_eq!(
        lock_store(&rig.store).list_outbox().expect("outbox").len(),
        1
    );
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/active")
            .is_empty()
    );
}

#[tokio::test]
async fn html_parse_rejection_falls_back_to_plain_chunks_through_outbox() {
    let rig = OutboxRig::new().await;
    lock_store(&rig.store)
        .set_session(CHAT_ID, "ses_outbox_html_fallback")
        .expect("bind session");
    rig.handle_message(1, "format me").await;
    let session_id = rig.session();
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    let answer = format!("**bold** {}", "x".repeat(5_000));
    rig.opencode
        .set_messages(&session_id, messages_with_answer(&prompt_id, &answer));
    rig.telegram.fail_next_send(
        400,
        "Bad Request: can't parse entities: unsupported start tag",
    );

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert!(rows.len() >= 2, "long answer should become multiple chunks");
    assert!(rows.iter().all(|row| row.kind == OutboxKind::Html));
    assert!(rows.iter().all(|row| row.fallback_payload.is_some()));

    let now = unix_ms_now();
    let report = rig.process_at(now + 1).await;
    assert_eq!(report.delivered, rows.len());
    assert_eq!(report.retried, 1);
    let requests = rig.telegram.sent_non_marker_messages();
    assert_eq!(
        requests.len(),
        rows.len() + 1,
        "one failed HTML attempt plus plain fallback sends"
    );
    assert_eq!(requests[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert!(
        requests[0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("<b>bold</b>"))
    );
    for plain in &requests[1..] {
        assert!(
            plain.get("parse_mode").is_none(),
            "fallback must be plain: {plain}"
        );
    }
    assert!(
        requests[1]["text"]
            .as_str()
            .is_some_and(|text| text.starts_with("**bold** "))
    );
    assert_eq!(
        rig.telegram.successful_non_marker_messages().len(),
        rows.len()
    );
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(
        lock_store(&rig.store)
            .active_runs()
            .expect("active")
            .is_empty()
    );
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert!(rows.iter().all(|row| row.status == OutboxStatus::Done));
    assert!(rows.iter().all(|row| row.payload.is_none()));
    assert_eq!(
        rows[0].last_error_kind.as_deref(),
        Some("html_parse_rejected")
    );
    assert_eq!(
        rows[1].last_error_kind.as_deref(),
        Some("html_plain_fallback")
    );
}

#[tokio::test]
async fn long_answer_document_success_and_transient_upload_retry() {
    let rig = OutboxRig::new().await;
    lock_store(&rig.store)
        .set_session(CHAT_ID, "ses_outbox_long_doc")
        .expect("bind session");
    rig.handle_message(1, "doc success").await;
    let answer = format!(
        "# Title\n\n{}",
        "y".repeat(DOCUMENT_THRESHOLD_UTF16_UNITS + 50)
    );
    rig.complete_with_answer(&answer).await;
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].kind, OutboxKind::Document);
    let report = rig.process_at(unix_ms_now() + 1).await;
    assert_eq!(report.delivered, 1);
    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].filename, RESPONSE_DOCUMENT_FILENAME);
    assert_eq!(
        documents[0].caption.as_deref(),
        Some(RESPONSE_DOCUMENT_CAPTION)
    );
    assert_eq!(documents[0].bytes, answer.as_bytes());
    assert!(rig.telegram.sent_non_marker_messages().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Done);
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Done);
    assert!(item.payload.is_none());
    assert!(item.fallback_payload.is_none());
    assert!(item.filename.is_none());
    assert!(item.caption.is_none());

    let rig = OutboxRig::new().await;
    lock_store(&rig.store)
        .set_session(CHAT_ID, "ses_outbox_doc_retry")
        .expect("bind session");
    rig.handle_message(1, "doc retry").await;
    let answer = format!(
        "# Retry\n\n{}",
        "w".repeat(DOCUMENT_THRESHOLD_UTF16_UNITS + 50)
    );
    rig.telegram
        .fail_next_document(500, "temporary document upload failure");
    rig.complete_with_answer(&answer).await;
    let backoff = OutboxBackoff::new(1_000, 5_000);
    let now = unix_ms_now() + 100_000;
    let first = rig.process_with(now, backoff, 1.0).await;
    assert_eq!(first.claimed, 1);
    assert_eq!(first.retried, 1);
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Pending);
    assert_eq!(item.last_error_kind.as_deref(), Some("server_error"));
    assert_eq!(item.next_attempt_at, now + 1_000);
    assert_eq!(rig.telegram.sent_documents().len(), 1);
    assert!(rig.telegram.sent_non_marker_messages().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.process_with(now + 999, backoff, 1.0).await.claimed, 0);
    let second = rig.process_with(now + 1_000, backoff, 1.0).await;
    assert_eq!(second.delivered, 1);
    assert_eq!(rig.telegram.sent_documents().len(), 2);
    assert!(rig.telegram.sent_non_marker_messages().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(rig.last_outbox().payload.is_none());
}

#[tokio::test]
async fn permanent_document_rejection_falls_back_to_chunked_delivery() {
    let rig = OutboxRig::new().await;
    lock_store(&rig.store)
        .set_session(CHAT_ID, "ses_outbox_doc_fallback")
        .expect("bind session");
    rig.handle_message(1, "doc fallback").await;
    let answer = "z".repeat(DOCUMENT_THRESHOLD_UTF16_UNITS + 10);
    rig.telegram
        .fail_next_document(400, "Bad Request: file is too big");
    rig.complete_with_answer(&answer).await;

    let now = unix_ms_now();
    let report = rig.process_at(now + 1).await;
    assert_eq!(report.superseded, 1);
    assert!(report.delivered >= 4);
    assert_eq!(rig.telegram.sent_documents().len(), 1);
    let sent = rig.telegram.sent_non_marker_messages();
    assert!(sent.len() >= 4);
    let mut joined = String::new();
    for message in &sent {
        assert_eq!(message["parse_mode"], json!(FORMATTED_PARSE_MODE));
        joined.push_str(message["text"].as_str().expect("text"));
    }
    assert_eq!(joined, answer);
    assert_eq!(rig.run(1).status, RunStatus::Done);
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(rows[0].status, OutboxStatus::Superseded);
    assert_eq!(rows[0].payload, None);
    assert_eq!(rows[0].fallback_payload, None);
    assert_eq!(rows[0].filename, None);
    assert_eq!(rows[0].caption, None);
    assert_eq!(
        rows[0].last_error_kind.as_deref(),
        Some("document_fallback")
    );
    assert!(rows[1..].iter().all(|row| row.status == OutboxStatus::Done));
    assert!(rows[1..].iter().all(|row| row.payload.is_none()));
}

#[tokio::test]
async fn non_retryable_notification_failure_scrubs_payload_and_does_not_retry() {
    let rig = OutboxRig::new().await;
    rig.dialogue
        .send_text(CHAT_ID, "SECRET_PERMANENT_NOTICE")
        .await
        .expect("enqueue");
    rig.telegram
        .fail_next_send(403, "Forbidden: bot was blocked");
    let now = unix_ms_now() + 10_000;
    let first = rig.process_at(now).await;
    assert_eq!(first.claimed, 1);
    assert_eq!(first.failed, 1);
    let item = rig.last_outbox();
    assert_eq!(item.status, OutboxStatus::Failed);
    assert_eq!(item.last_error_kind.as_deref(), Some("api_forbidden"));
    assert_eq!(item.attempts, 1);
    assert!(item.payload.is_none());
    assert!(!format!("{item:?}").contains("SECRET_PERMANENT_NOTICE"));
    assert_eq!(rig.telegram.sent_non_marker_messages().len(), 1);
    assert_eq!(rig.telegram.successful_non_marker_messages().len(), 0);

    let second = rig.process_at(now + 60_000).await;
    assert_eq!(second.claimed, 0);
    assert_eq!(rig.telegram.sent_non_marker_messages().len(), 1);
}

#[tokio::test]
async fn interrupted_sending_rows_recover_after_restart_and_deliver_in_order() {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("ghost-link.db");
    let telegram = MockTelegram::start().await;
    let opencode = MockOpencode::start().await;
    {
        let store = Arc::new(Mutex::new(Store::open(&path).expect("open store")));
        let dialogue = build_dialogue(&telegram, &opencode, Arc::clone(&store));
        dialogue
            .send_text(CHAT_ID, "first restart message")
            .await
            .expect("enqueue first");
        dialogue
            .send_text(CHAT_ID, "second restart message")
            .await
            .expect("enqueue second");
        let claimed = lock_store(&store)
            .claim_next_outbox_due(unix_ms_now())
            .expect("claim")
            .expect("due");
        assert_eq!(claimed.status, OutboxStatus::Sending);
        assert!(claimed.payload.is_some());
    }
    let store = Arc::new(Mutex::new(Store::open(&path).expect("reopen store")));
    let before = lock_store(&store).list_outbox().expect("outbox");
    assert_eq!(before[0].status, OutboxStatus::Sending);
    assert_eq!(before[1].status, OutboxStatus::Pending);
    let dialogue = build_dialogue(&telegram, &opencode, Arc::clone(&store));
    let worker = Arc::new(OutboxWorker::new(Arc::clone(&dialogue)).with_fixed_jitter(0.5));
    let handle = worker.start();

    wait_for(Duration::from_secs(3), || {
        let store = lock_store(&store);
        store.outbox_counts().expect("counts").done == 2
            && telegram.successful_non_marker_messages().len() == 2
    })
    .await;
    handle.shutdown().await;

    let texts: Vec<String> = telegram
        .successful_non_marker_messages()
        .into_iter()
        .filter_map(|message| {
            message
                .get("text")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .collect();
    assert_eq!(
        texts,
        vec![
            "first restart message".to_owned(),
            "second restart message".to_owned()
        ]
    );
    let rows = lock_store(&store).list_outbox().expect("outbox");
    assert!(rows.iter().all(|row| row.status == OutboxStatus::Done));
    assert!(rows.iter().all(|row| row.payload.is_none()));
    assert_eq!(
        rows[0].attempts, 2,
        "recovered interrupted item was attempted twice"
    );
    assert_eq!(rows[1].attempts, 1);
}

#[tokio::test]
async fn interactive_keyboards_callbacks_and_drafts_are_not_outboxed_or_retried() {
    let rig = OutboxRig::new().await;
    lock_store(&rig.store)
        .set_session(CHAT_ID, "ses_outbox_interactive")
        .expect("bind session");
    rig.handle_message(1, "first").await;
    rig.handle_message(2, "second while busy").await;
    let session_id = rig.session();

    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    assert_eq!(
        rig.telegram.keyboard_messages().len(),
        1,
        "busy keyboard is sent directly"
    );
    let queue_data = keyboard["inline_keyboard"][0][0]["callback_data"]
        .as_str()
        .expect("queue callback data");
    assert!(
        lock_store(&rig.store)
            .list_outbox()
            .expect("outbox")
            .is_empty(),
        "action-bearing keyboard must never enter outbox"
    );

    rig.telegram
        .fail_next_answer_callback(500, "temporary callback answer failure");
    let callback = accepted_callback(queue_data);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("queue callback");
    assert_eq!(rig.telegram.answer_callback_requests().len(), 1);
    assert!(
        lock_store(&rig.store)
            .list_outbox()
            .expect("outbox")
            .is_empty(),
        "callback query answers are ephemeral and never outboxed"
    );
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("queue count"),
        1
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    rig.dialogue
        .handle_callback(&accepted_callback(queue_data))
        .await
        .expect("duplicate callback");
    assert_eq!(rig.telegram.answer_callback_requests().len(), 2);
    assert_eq!(
        rig.telegram.answer_callback_requests()[1]["text"],
        json!(crate::dialogue::CALLBACK_UNAVAILABLE_REPLY)
    );
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("queue count"),
        1
    );
    assert!(
        lock_store(&rig.store)
            .list_outbox()
            .expect("outbox")
            .is_empty()
    );

    let permission: ServerEvent = serde_json::from_value(json!({
        "id": "evt_perm_outbox",
        "type": "permission.asked",
        "data": {
            "id": "per_outbox_1",
            "sessionID": session_id,
            "action": "shell",
            "resources": ["ls"],
            "save": ["ls *"]
        }
    }))
    .expect("permission event");
    rig.dialogue
        .handle_server_event(&permission)
        .await
        .expect("permission asked");
    assert!(
        lock_store(&rig.store)
            .list_outbox()
            .expect("outbox")
            .is_empty()
    );

    rig.dialogue
        .handle_server_event(&streaming_event(
            "session.text.delta",
            json!({
                "sessionID": session_id,
                "assistantMessageID": "msg_stream",
                "ordinal": 0,
                "delta": "ephemeral preview"
            }),
        ))
        .await
        .expect("streaming delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;
    assert_eq!(
        rig.telegram.sent_drafts()[0]["text"],
        json!("ephemeral preview")
    );
    assert!(
        lock_store(&rig.store)
            .list_outbox()
            .expect("outbox")
            .is_empty(),
        "streaming drafts must never be persisted"
    );
}

#[test]
fn outbox_delivery_logs_never_include_content_or_error_description() {
    struct LogBuffer(Arc<Mutex<Vec<u8>>>);
    impl std::io::Write for LogBuffer {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .extend_from_slice(buf);
            Ok(buf.len())
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let buffer = Arc::new(Mutex::new(Vec::<u8>::new()));
    let writer_buffer = Arc::clone(&buffer);
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || LogBuffer(Arc::clone(&writer_buffer)))
        .finish();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("current-thread runtime");

    tracing::subscriber::with_default(subscriber, || {
        runtime.block_on(async {
            let rig = OutboxRig::new().await;
            rig.dialogue
                .send_text(CHAT_ID, "SECRET_OUTBOX_CONTENT_XYZ")
                .await
                .expect("enqueue");
            rig.telegram
                .fail_next_send(500, "Internal Server Error SECRET_ERROR_DESCRIPTION_ABC");
            let _ = rig
                .process_with(
                    unix_ms_now() + 10_000,
                    OutboxBackoff::new(1_000, 5_000),
                    1.0,
                )
                .await;
            rig.dialogue
                .send_text(CHAT_ID, "SECRET_PERMANENT_CONTENT_QQQ")
                .await
                .expect("enqueue");
            rig.telegram
                .fail_next_send(400, "Bad Request SECRET_PERMANENT_DESCRIPTION_ZZZ");
            let _ = rig
                .process_with(
                    unix_ms_now() + 20_000,
                    OutboxBackoff::new(1_000, 5_000),
                    1.0,
                )
                .await;
        });
    });

    let logs = String::from_utf8(
        buffer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone(),
    )
    .expect("logs UTF-8");
    for secret in [
        "SECRET_OUTBOX_CONTENT_XYZ",
        "SECRET_ERROR_DESCRIPTION_ABC",
        "SECRET_PERMANENT_CONTENT_QQQ",
        "SECRET_PERMANENT_DESCRIPTION_ZZZ",
        TEST_TELEGRAM_TOKEN,
    ] {
        assert!(
            !logs.contains(secret),
            "secret leaked to logs: {secret}: {logs}"
        );
    }
}

#[tokio::test]
async fn switch_marker_outbox_rows_precede_replies_fifo_and_scrub_after_delivery() {
    let rig = OutboxRig::new().await;
    rig.handle_message(1, "/new").await;
    let session_id = rig.session();
    let marker = crate::dialogue::switch_marker_text("ghostlink", None, Some(&session_id));
    assert!(rig.telegram.sent_texts().is_empty());
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].kind, OutboxKind::Text);
    assert_eq!(rows[0].purpose, OutboxPurpose::Notification);
    assert_eq!(rows[0].run_id, None);
    assert_eq!(rows[0].dedupe_key, None);
    assert_eq!(rows[0].payload.as_deref(), Some(marker.as_bytes()));
    assert_eq!(
        rows[1].payload.as_deref(),
        Some(crate::dialogue::NEW_SESSION_REPLY.as_bytes())
    );
    assert!(rows[0].id < rows[1].id);

    let now = unix_ms_now() + 1_000;
    let report = rig
        .process_with(now, OutboxBackoff::new(1_000, 5_000), 0.5)
        .await;
    assert_eq!(report.delivered, 2);
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            marker.clone(),
            crate::dialogue::NEW_SESSION_REPLY.to_owned()
        ]
    );
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert!(rows.iter().all(|row| row.status == OutboxStatus::Done));
    assert!(rows.iter().all(|row| row.payload.is_none()));
    assert_eq!(
        lock_store(&rig.store).outbox_counts().expect("counts").done,
        2
    );
}

#[tokio::test]
async fn switch_marker_alias_label_is_used_and_fifo_before_mode_reply() {
    let rig = OutboxRig::new().await;
    {
        let store = lock_store(&rig.store);
        store
            .set_session(CHAT_ID, "ses_alias_label")
            .expect("bind session");
        store
            .upsert_alias(CHAT_ID, "ghostlink", "ses_alias_label", "work")
            .expect("alias");
    }
    rig.handle_message(1, "/mode bridge").await;
    let marker =
        crate::dialogue::switch_marker_text("ghostlink", Some("work"), Some("ses_alias_label"));
    assert_eq!(marker, "─── переключено на ghostlink / work ───");
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].payload.as_deref(), Some(marker.as_bytes()));
    assert_eq!(
        rows[1].payload.as_deref(),
        Some(b"Mode: bridge.".as_slice())
    );
    assert!(rows[0].id < rows[1].id);
    assert!(rig.telegram.sent_texts().is_empty());

    let report = rig
        .process_with(unix_ms_now() + 1_000, OutboxBackoff::new(1_000, 5_000), 0.5)
        .await;
    assert_eq!(report.delivered, 2);
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![marker, "Mode: bridge.".to_owned()]
    );
}

#[tokio::test]
async fn switch_marker_retry_is_durable_and_never_leaks_into_prompt_or_other_rows() {
    let rig = OutboxRig::new().await;
    rig.handle_message(1, "hello marker retry").await;
    let session_id = rig.session();
    let marker = crate::dialogue::switch_marker_text("ghostlink", None, Some(&session_id));
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, OutboxStatus::Pending);
    assert_eq!(rows[0].payload.as_deref(), Some(marker.as_bytes()));

    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("hello marker retry\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    let prompt_json = prompts[0].json().to_string();
    assert!(!prompt_json.contains("переключено"));
    assert!(!prompt_json.contains(&marker));
    assert!(!prompt_json.contains("───"));
    assert_eq!(prompt_json.matches("└─").count(), 1);
    assert!(!prompt_json.contains(&session_id));
    {
        let store = lock_store(&rig.store);
        assert!(
            store
                .list_queued_prompts(&session_id)
                .expect("queued")
                .is_empty()
        );
        assert!(store.list_active_forms().expect("forms").is_empty());
        assert!(
            store
                .list_unconsumed_permission_actions()
                .expect("permissions")
                .is_empty()
        );
        assert!(
            store
                .list_unconsumed_stale_message_actions()
                .expect("stale")
                .is_empty()
        );
        assert!(
            store
                .list_unconsumed_form_actions()
                .expect("form actions")
                .is_empty()
        );
    }

    rig.telegram.drop_next_send();
    let now = unix_ms_now() + 1_000;
    let backoff = OutboxBackoff::new(1_000, 5_000);
    let first = rig.process_with(now, backoff, 1.0).await;
    assert_eq!(first.claimed, 1);
    assert_eq!(first.retried, 1);
    assert!(rig.telegram.successful_sent_messages().is_empty());
    assert_eq!(rig.telegram.sent_texts(), vec![marker.clone()]);
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].status, OutboxStatus::Pending);
    assert_eq!(rows[0].attempts, 1);
    assert_eq!(rows[0].payload.as_deref(), Some(marker.as_bytes()));
    let retry_at = rows[0].next_attempt_at;

    let second = rig.process_with(retry_at, backoff, 1.0).await;
    assert_eq!(second.delivered, 1);
    let successful: Vec<String> = rig
        .telegram
        .successful_sent_messages()
        .into_iter()
        .filter_map(|body| body["text"].as_str().map(str::to_owned))
        .collect();
    assert_eq!(successful, vec![marker.clone()]);
    assert_eq!(rig.telegram.sent_texts().len(), 2);
    let rows = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(rows[0].status, OutboxStatus::Done);
    assert!(rows[0].payload.is_none());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}
