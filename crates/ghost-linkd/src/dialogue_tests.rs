//! Dialogue, run finalization, reconciliation, and message-splitting tests.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghost_link_core::{
    AcceptedCallback, AcceptedUpdate, Admission, CallbackAction, CallbackAdmission,
    CallbackQueryUpdate, ChatKind, MessageUpdate, Redacted, RunStatus, admit_callback,
    admit_update,
};
use ghost_link_opencode::{OpencodeClient, ServerEvent};
use ghost_link_store::{
    NewPendingAction, NewQueuedPrompt, PENDING_ACTION_KIND_BUSY_CHOICE,
    PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM, PENDING_ACTION_KIND_PERMISSION_CHOICE,
    PendingAction, PendingPermission, RunRecord, Store,
};
use ghost_link_tg::Url;
use serde_json::{Value, json};

use crate::dialogue::{
    BUSY_SESSION_REPLY, CALLBACK_INTERRUPTING_REPLY, CALLBACK_PERMISSION_ALWAYS_ALLOWED_REPLY,
    CALLBACK_PERMISSION_ALWAYS_CONFIRM_REPLY, CALLBACK_PERMISSION_DENIED_REPLY,
    CALLBACK_PERMISSION_DOCUMENT_FAILED_REPLY, CALLBACK_PERMISSION_FAILED_REPLY,
    CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY, CALLBACK_QUEUED_REPLY, CALLBACK_UNAVAILABLE_REPLY,
    CANCEL_NO_ACTIVE_REPLY, CANCEL_REQUESTED_REPLY, Dialogue, FORMATTED_PARSE_MODE, HELP_REPLY,
    INTERRUPT_BUTTON_TEXT, NEW_BLOCKED_ACTIVE_RUN_REPLY, NEW_SESSION_FAILED_REPLY,
    NEW_SESSION_REPLY, ONLY_TEXT_SUPPORTED_REPLY, PERMISSION_ALWAYS_BUTTON_TEXT,
    PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT, PERMISSION_CONFIRM_DENY_BUTTON_TEXT,
    PERMISSION_DENY_BUTTON_TEXT, PERMISSION_EXPIRED_NOTICE, PERMISSION_ONCE_BUTTON_TEXT,
    PERMISSION_REQUEST_DOCUMENT_CAPTION, PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE,
    PERMISSION_REQUEST_DOCUMENT_PREFIX, PERMISSION_REQUEST_DOCUMENT_PROMPT,
    PERMISSION_RULE_DOCUMENT_CAPTION, PERMISSION_RULE_DOCUMENT_FAILED_DENIED_NOTICE,
    PERMISSION_RULE_DOCUMENT_PREFIX, PERMISSION_RULE_DOCUMENT_PROMPT, PROMPT_FAILED_REPLY,
    PROMPT_SESSION_FAILED_REPLY, QUEUE_BUTTON_TEXT, RESPONSE_DOCUMENT_CAPTION,
    RESPONSE_DOCUMENT_FILENAME, RUN_ABORTED_NOTICE, RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE,
    RUN_FAILED_NOTICE, RUN_NO_ANSWER_NOTICE, RunOutcome, START_REPLY, classify_turn, lock_store,
    split_message,
};
use crate::format::{DOCUMENT_THRESHOLD_UTF16_UNITS, TELEGRAM_SAFE_MESSAGE_UTF16_UNITS, utf16_len};
use crate::test_support::{MockOpencode, MockTelegram, success_messages_for_prompt, wait_for};

const OWNER_ID: u64 = 123_456_789;
const CHAT_ID: i64 = 123_456_789;
const OTHER_CHAT_ID: i64 = 987_654_321;
const MESSAGE_DATE: i64 = 1_767_000_000;
const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";
const FINAL_ANSWER: &str = "MOCK_TEXT: hello from mock";

struct DialogueRig {
    telegram: MockTelegram,
    opencode: MockOpencode,
    store: Arc<Mutex<Store>>,
    dialogue: Arc<Dialogue>,
}

impl DialogueRig {
    async fn new() -> Self {
        Self::with_ttl(300).await
    }

    async fn with_ttl(ttl_secs: u64) -> Self {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let dialogue = Arc::new(Dialogue::new(
            Arc::new(telegram.client()),
            Arc::new(opencode.client()),
            Arc::clone(&store),
            PathBuf::from(PROJECT_DIR),
            ttl_secs,
        ));
        Self {
            telegram,
            opencode,
            store,
            dialogue,
        }
    }

    fn accepted(update_id: i64, text: Option<&str>) -> AcceptedUpdate {
        accepted_update(update_id, OWNER_ID, CHAT_ID, text)
    }

    async fn handle(&self, update_id: i64, text: Option<&str>) {
        self.dialogue
            .handle_update(&Self::accepted(update_id, text))
            .await
            .expect("handle update");
    }

    fn session(&self) -> Option<String> {
        lock_store(&self.store)
            .get_session(CHAT_ID)
            .expect("get session")
    }

    fn run(&self, run_id: i64) -> RunRecord {
        lock_store(&self.store)
            .get_run(run_id)
            .expect("get run")
            .expect("run exists")
    }

    fn active_runs(&self) -> Vec<RunRecord> {
        lock_store(&self.store).active_runs().expect("active runs")
    }

    fn active_run(&self, session_id: &str) -> Option<RunRecord> {
        lock_store(&self.store)
            .active_run(session_id)
            .expect("active run")
    }

    fn messages_requests(&self, session_id: &str) -> usize {
        let target = format!("/api/session/{session_id}/message");
        self.opencode
            .requests_matching("GET", |path| path == target)
            .len()
    }

    fn prepare_active_run(&self, chat_id: i64, session_id: &str, prompt_id: &str) -> RunRecord {
        let store = lock_store(&self.store);
        store
            .set_session(chat_id, session_id)
            .expect("set session mapping");
        store
            .create_run(chat_id, session_id, Some(prompt_id), MESSAGE_DATE)
            .expect("create active run")
    }

    async fn complete_with_answer(&self, session_id: &str, answer: &str) {
        let prompt_id = self
            .active_run(session_id)
            .expect("active run")
            .prompt_message_id
            .expect("active prompt id");
        self.opencode
            .set_messages(session_id, messages_with_answer(&prompt_id, answer));
        self.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", session_id))
            .await
            .expect("success event");
    }
}

fn messages_with_answer(prompt_id: &str, answer: &str) -> Value {
    json!([
        { "id": "msg_idle", "type": "idle", "outcome": "succeeded" },
        {
            "id": "msg_a",
            "type": "assistant",
            "content": [{ "type": "text", "text": answer }],
            "finish": "stop"
        },
        { "id": prompt_id, "type": "user", "text": "prompt" }
    ])
}

fn assert_balanced_telegram_html(html: &str) {
    let mut stack: Vec<String> = Vec::new();
    let mut rest = html;
    while let Some(position) = rest.find('<') {
        assert!(
            !rest[..position].contains('>'),
            "unescaped '>' in text: {html:?}"
        );
        let after_open = &rest[position + 1..];
        let end = after_open.find('>').expect("tag must close");
        let tag = &after_open[..end];
        if let Some(name) = tag.strip_prefix('/') {
            let expected = stack.pop().expect("closing tag must match open tag");
            assert_eq!(name, expected, "mismatched closing tag in {html:?}");
        } else {
            let name = tag
                .split_whitespace()
                .next()
                .expect("tag must have name")
                .to_owned();
            assert!(
                matches!(
                    name.as_str(),
                    "b" | "i" | "code" | "pre" | "a" | "blockquote"
                ),
                "unsupported tag <{name}> in {html:?}"
            );
            stack.push(name);
        }
        rest = &after_open[end + 1..];
    }
    assert!(!rest.contains('<') && !rest.contains('>'), "{html:?}");
    assert!(stack.is_empty(), "unclosed tags {stack:?} in {html:?}");
}

fn accepted_update(
    update_id: i64,
    from_id: u64,
    chat_id: i64,
    text: Option<&str>,
) -> AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        from_id: Some(from_id),
        chat_id,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date: MESSAGE_DATE,
    };
    match admit_update(&update, &[OWNER_ID]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("test update must be accepted: {reason}"),
    }
}

fn execution_event(kind: &str, session_id: &str) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_test_001",
        "created": 1_798_542_350_868i64,
        "type": kind,
        "data": { "sessionID": session_id }
    }))
    .expect("parse ServerEvent")
}

fn assert_success_prompt_was_sent(opencode: &MockOpencode, session_id: &str, text: &str) {
    let prompts = opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].target,
        format!("/api/session/{session_id}/prompt")
    );
    let body = prompts[0].json();
    assert_eq!(body["text"], json!(text));
    assert_eq!(body["delivery"], json!("queue"));
    assert_eq!(body["resume"], json!(true));
    let prompt_id = body["id"].as_str().expect("prompt id");
    assert!(prompt_id.starts_with("msg_"), "{prompt_id}");
    assert_eq!(prompt_id.len(), "msg_".len() + 32);
}

#[tokio::test]
async fn start_and_help_replies_are_static_and_do_not_touch_opencode() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("/start")).await;
    rig.handle(2, Some("/help")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![START_REPLY.to_owned(), HELP_REPLY.to_owned()]
    );
    for command in ["/start", "/help", "/new", "/status", "/cancel", "/stop"] {
        assert!(HELP_REPLY.contains(command), "{HELP_REPLY}");
    }
    assert!(HELP_REPLY.contains("prompt"));
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn new_creates_session_with_client_id_project_and_stores_mapping() {
    let rig = DialogueRig::new().await;
    rig.handle(10, Some("/new")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![NEW_SESSION_REPLY.to_owned()]
    );
    let create_requests = rig.opencode.session_create_requests();
    assert_eq!(create_requests.len(), 1);
    let body = create_requests[0].json();
    let session_id = body["id"].as_str().expect("session id").to_owned();
    assert!(session_id.starts_with("ses_"), "{session_id}");
    assert_eq!(session_id.len(), "ses_".len() + 32);
    assert!(
        session_id["ses_".len()..]
            .chars()
            .all(|character| character.is_ascii_hexdigit()),
        "{session_id}"
    );
    assert_eq!(body["location"]["directory"], json!(PROJECT_DIR));
    assert_eq!(body["title"], json!("GhostLink"));
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
    assert!(rig.active_runs().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    let sent = rig.telegram.sent_texts();
    assert!(!sent[0].contains(PROJECT_DIR));
    assert!(!sent[0].contains(&session_id));
}

#[tokio::test]
async fn new_is_blocked_while_current_session_has_active_run() {
    let rig = DialogueRig::new().await;
    rig.handle(11, Some("/new")).await;
    let session_id = rig.session().expect("session exists");
    rig.prepare_active_run(CHAT_ID, &session_id, "msg_existing");

    rig.handle(12, Some("/new")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            NEW_SESSION_REPLY.to_owned(),
            NEW_BLOCKED_ACTIVE_RUN_REPLY.to_owned()
        ]
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
}

#[tokio::test]
async fn new_failure_replies_honestly_and_does_not_store_mapping() {
    let rig = DialogueRig::new().await;
    rig.opencode.fail_session_create(500);
    rig.handle(13, Some("/new")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![NEW_SESSION_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.session(), None);
    assert!(rig.active_runs().is_empty());

    rig.opencode.allow_session_create();
    rig.handle(14, Some("/new")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            NEW_SESSION_FAILED_REPLY.to_owned(),
            NEW_SESSION_REPLY.to_owned()
        ]
    );
    assert!(rig.session().is_some());
}

#[tokio::test]
async fn plain_text_creates_session_once_and_reuses_it_after_completion() {
    let rig = DialogueRig::new().await;
    rig.handle(20, Some("first prompt")).await;

    assert!(rig.telegram.sent_texts().is_empty());
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    let session_id = rig.session().expect("auto-created session");
    assert_success_prompt_was_sent(&rig.opencode, &session_id, "first prompt");
    assert_eq!(rig.active_runs().len(), 1);

    let run = rig.active_runs()[0].clone();
    assert!(
        lock_store(&rig.store)
            .transition_run(run.id, RunStatus::Done, MESSAGE_DATE + 1)
            .expect("finish first run")
    );

    rig.handle(21, Some("second prompt")).await;
    assert_eq!(
        rig.opencode.session_create_requests().len(),
        1,
        "existing session must be reused"
    );
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[1].target,
        format!("/api/session/{session_id}/prompt")
    );
    assert_eq!(prompts[1].json()["text"], json!("second prompt"));
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
    assert_eq!(rig.telegram.sent_texts().len(), 0);
}

#[tokio::test]
async fn plain_text_creation_failure_replies_honestly_without_run() {
    let rig = DialogueRig::new().await;
    rig.opencode.fail_session_create(503);
    rig.handle(22, Some("hello")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![PROMPT_SESSION_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
}

#[tokio::test]
async fn message_without_text_replies_that_only_text_is_supported() {
    let rig = DialogueRig::new().await;
    rig.handle(23, None).await;
    rig.handle(24, Some("   ")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            ONLY_TEXT_SUPPORTED_REPLY.to_owned(),
            ONLY_TEXT_SUPPORTED_REPLY.to_owned()
        ]
    );
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn busy_session_sends_choice_buttons_stores_pending_action_and_starts_nothing() {
    let rig = DialogueRig::new().await;
    rig.handle(30, Some("first")).await;
    let session_id = rig.session().expect("session");
    let active_before = rig.active_run(&session_id).expect("active run");

    rig.handle(31, Some("second prompt")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![BUSY_SESSION_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let active_after = rig.active_runs();
    assert_eq!(active_after.len(), 1);
    assert_eq!(active_after[0], active_before);

    let keyboard = rig.telegram.last_reply_markup().expect("keyboard sent");
    let rows = keyboard["inline_keyboard"]
        .as_array()
        .expect("keyboard rows");
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0][0]["text"], json!(QUEUE_BUTTON_TEXT));
    assert_eq!(rows[1][0]["text"], json!(INTERRUPT_BUTTON_TEXT));
    let queue_data = rows[0][0]["callback_data"].as_str().expect("queue data");
    let interrupt_data = rows[1][0]["callback_data"]
        .as_str()
        .expect("interrupt data");
    assert!(queue_data.starts_with("q:"), "{queue_data}");
    assert!(interrupt_data.starts_with("x:"), "{interrupt_data}");
    assert!(queue_data.len() <= 64 && interrupt_data.len() <= 64);
    let key = queue_data.strip_prefix("q:").expect("queue key");
    assert_eq!(interrupt_data.strip_prefix("x:"), Some(key));
    assert_eq!(key.len(), 32);
    assert!(
        key.bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );

    let pending = lock_store(&rig.store)
        .get_pending_action(key)
        .expect("get pending")
        .expect("pending action stored");
    assert_eq!(pending.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(pending.chat_id, CHAT_ID);
    assert_eq!(pending.from_id, OWNER_ID);
    assert_eq!(pending.session_id.as_deref(), Some(session_id.as_str()));
    assert_eq!(pending.prompt_text, "second prompt");
    assert_eq!(pending.consumed_at, None);
    assert_eq!(pending.expires_at - pending.created_at, 300);
    assert!(!format!("{pending:?}").contains("second prompt"));
    assert!(lock_store(&rig.store).list_all().expect("inbox").is_empty());
}

fn accepted_callback(
    action: CallbackAction,
    key: &str,
    from_id: u64,
    chat_id: i64,
) -> AcceptedCallback {
    let data = action.callback_data(key).expect("build callback data");
    let query = CallbackQueryUpdate {
        update_id: 900,
        callback_query_id: "callback-test".to_owned(),
        from_id: Some(from_id),
        chat_id: Some(chat_id),
        message_id: Some(1),
        chat_kind: Some(ChatKind::Private),
        data: Some(data),
    };
    match admit_callback(&query, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
        CallbackAdmission::Accepted(accepted) => accepted,
        CallbackAdmission::Rejected(reason) => panic!("callback must pass ingress: {reason}"),
    }
}

fn pending_for(
    key: &str,
    from_id: u64,
    chat_id: i64,
    session_id: &str,
    prompt_text: &str,
    now: i64,
    expires_at: i64,
) -> NewPendingAction {
    NewPendingAction {
        key: key.to_owned(),
        kind: PENDING_ACTION_KIND_BUSY_CHOICE.to_owned(),
        chat_id,
        from_id,
        session_id: Some(session_id.to_owned()),
        prompt_text: prompt_text.to_owned(),
        message_id: None,
        permission: None,
        created_at: now,
        expires_at,
    }
}

#[tokio::test]
async fn queue_callback_enqueues_once_starts_after_success_and_ignores_double_click() {
    let rig = DialogueRig::new().await;
    rig.handle(32, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let key = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    // Active run exists, so the queue callback only enqueues and does not start.
    {
        lock_store(&rig.store)
            .create_pending_action(&pending_for(
                key,
                OWNER_ID,
                CHAT_ID,
                &session_id,
                "queued prompt",
                MESSAGE_DATE,
                i64::MAX,
            ))
            .expect("create pending");
    }
    let callback = accepted_callback(CallbackAction::Queue, key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("queue callback");
    assert_eq!(
        rig.telegram.answer_callback_requests(),
        vec![json!({ "callback_query_id": "callback-test", "text": CALLBACK_QUEUED_REPLY })]
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("list queue");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt_text, "queued prompt");
    assert!(queued[0].prompt_message_id.starts_with("msg_"));
    assert_eq!(queued[0].prompt_message_id.len(), "msg_".len() + 32);

    // Double click is rejected with the generic unavailable text and queues nothing.
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("double click");
    assert_eq!(
        rig.telegram.answer_callback_requests()[1],
        json!({ "callback_query_id": "callback-test", "text": CALLBACK_UNAVAILABLE_REPLY })
    );
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );

    // Completing the active run delivers its answer and starts the queued prompt once.
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    assert_eq!(rig.run(1).status, RunStatus::Done);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1].json()["id"], json!(queued[0].prompt_message_id));
    assert_eq!(prompts[1].json()["text"], json!("queued prompt"));
    assert_eq!(prompts[1].json()["delivery"], json!("queue"));
    assert_eq!(prompts[1].json()["resume"], json!(true));
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        0
    );
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
    assert_eq!(
        active[0].prompt_message_id,
        Some(queued[0].prompt_message_id.clone())
    );
    assert_eq!(active[0].status, RunStatus::Running);

    // Reconcile while the second run is active in the backend cannot start it again.
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    rig.dialogue
        .reconcile()
        .await
        .expect("reconcile sees active second run");
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(rig.run(2).status, RunStatus::Running);
}

#[tokio::test]
async fn interrupt_and_send_callback_interrupts_then_starts_queued_after_interrupted_event() {
    let rig = DialogueRig::new().await;
    rig.handle(33, Some("slow first")).await;
    let session_id = rig.session().expect("session");
    let key = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    lock_store(&rig.store)
        .create_pending_action(&pending_for(
            key,
            OWNER_ID,
            CHAT_ID,
            &session_id,
            "urgent second",
            MESSAGE_DATE,
            i64::MAX,
        ))
        .expect("create pending");

    let callback = accepted_callback(CallbackAction::InterruptAndSend, key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("interrupt callback");
    let interrupts = rig.opencode.interrupt_requests();
    assert_eq!(interrupts.len(), 1);
    assert_eq!(
        interrupts[0].target,
        format!("/api/session/{session_id}/interrupt?resume=false")
    );
    assert_eq!(
        rig.telegram.answer_callback_requests(),
        vec![json!({ "callback_query_id": "callback-test", "text": CALLBACK_INTERRUPTING_REPLY })]
    );
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queue");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].priority, 1);

    // Double click does not interrupt or enqueue twice.
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("double click");
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );
    assert_eq!(
        rig.telegram.answer_callback_requests()[1]["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1].json()["id"], json!(queued[0].prompt_message_id));
    assert_eq!(prompts[1].json()["text"], json!("urgent second"));
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        0
    );
}

#[tokio::test]
async fn interrupt_failure_answers_queued_and_prompt_starts_after_old_run_finishes() {
    let rig = DialogueRig::new().await;
    rig.handle(34, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("prompt");
    let key = "11111111111111111111111111111111";
    lock_store(&rig.store)
        .create_pending_action(&pending_for(
            key,
            OWNER_ID,
            CHAT_ID,
            &session_id,
            "queued after failure",
            MESSAGE_DATE,
            i64::MAX,
        ))
        .expect("pending");
    rig.opencode.fail_interrupt(500);

    rig.dialogue
        .handle_callback(&accepted_callback(
            CallbackAction::InterruptAndSend,
            key,
            OWNER_ID,
            CHAT_ID,
        ))
        .await
        .expect("callback");
    assert_eq!(
        rig.telegram.answer_callback_requests()[0]["text"],
        json!(crate::dialogue::CALLBACK_INTERRUPT_FAILED_REPLY)
    );
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success");
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(
        rig.opencode.prompt_requests()[1].json()["text"],
        json!("queued after failure")
    );
}

#[tokio::test]
async fn wrong_user_expired_and_unknown_callbacks_never_execute_pending_prompt() {
    let rig = DialogueRig::new().await;
    rig.handle(35, Some("first")).await;
    let session_id = rig.session().expect("session");
    let key = "22222222222222222222222222222222";
    lock_store(&rig.store)
        .create_pending_action(&pending_for(
            key,
            OWNER_ID,
            CHAT_ID,
            &session_id,
            "protected prompt",
            MESSAGE_DATE,
            i64::MAX,
        ))
        .expect("pending");

    let wrong_user = accepted_callback(
        CallbackAction::Queue,
        key,
        OTHER_CHAT_ID as u64,
        OTHER_CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&wrong_user)
        .await
        .expect("wrong user");
    assert_eq!(
        rig.telegram.answer_callback_requests()[0]["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    let row = lock_store(&rig.store)
        .get_pending_action(key)
        .expect("get")
        .expect("row");
    assert_eq!(
        row.consumed_at, None,
        "wrong user must not consume pending action"
    );
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        0
    );

    // The correct user can still consume the untouched action.
    let valid = accepted_callback(CallbackAction::Queue, key, OWNER_ID, CHAT_ID);
    rig.dialogue.handle_callback(&valid).await.expect("valid");
    assert_eq!(
        rig.telegram.answer_callback_requests()[1]["text"],
        json!(CALLBACK_QUEUED_REPLY)
    );
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );

    // Expired action: answered generically, never enqueued/consumed as taken.
    let expired_key = "33333333333333333333333333333333";
    lock_store(&rig.store)
        .create_pending_action(&pending_for(
            expired_key,
            OWNER_ID,
            CHAT_ID,
            &session_id,
            "expired prompt",
            MESSAGE_DATE,
            1,
        ))
        .expect("expired pending");
    let expired = accepted_callback(CallbackAction::Queue, expired_key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&expired)
        .await
        .expect("expired");
    assert_eq!(
        rig.telegram.answer_callback_requests()[2]["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    let expired_row = lock_store(&rig.store)
        .get_pending_action(expired_key)
        .expect("get")
        .expect("row");
    assert_eq!(expired_row.consumed_at, None);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );

    // Unknown key is also generic and never executes.
    let unknown_key = "44444444444444444444444444444444";
    let unknown = accepted_callback(CallbackAction::Queue, unknown_key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&unknown)
        .await
        .expect("unknown");
    assert_eq!(
        rig.telegram.answer_callback_requests()[3]["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

#[tokio::test]
async fn callback_answer_failure_is_logged_best_effort_and_action_still_runs() {
    let rig = DialogueRig::new().await;
    rig.handle(36, Some("first")).await;
    let session_id = rig.session().expect("session");
    let key = "55555555555555555555555555555555";
    lock_store(&rig.store)
        .create_pending_action(&pending_for(
            key,
            OWNER_ID,
            CHAT_ID,
            &session_id,
            "still queued",
            MESSAGE_DATE,
            i64::MAX,
        ))
        .expect("pending");
    rig.telegram
        .fail_next_answer_callback(500, "temporary answer failure");
    let callback = accepted_callback(CallbackAction::Queue, key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("answer failure is non-fatal");
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );
    assert_eq!(rig.telegram.answer_callback_requests().len(), 1);
}

#[tokio::test]
async fn cancel_command_without_active_run_does_not_call_backend_and_stop_alias_works() {
    let rig = DialogueRig::new().await;
    rig.handle(37, Some("/cancel")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![CANCEL_NO_ACTIVE_REPLY.to_owned()]
    );
    assert!(rig.opencode.requests().is_empty());

    rig.handle(38, Some("/new")).await;
    rig.handle(39, Some("/stop")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            CANCEL_NO_ACTIVE_REPLY.to_owned(),
            NEW_SESSION_REPLY.to_owned(),
            CANCEL_NO_ACTIVE_REPLY.to_owned(),
        ]
    );
    assert!(rig.opencode.interrupt_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
}

#[tokio::test]
async fn cancel_with_active_run_interrupts_clears_queue_and_stop_alias_is_same() {
    let rig = DialogueRig::new().await;
    rig.handle(40, Some("first")).await;
    let session_id = rig.session().expect("session");
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "queued to clear".to_owned(),
            prompt_message_id: "msg_queued_clear".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue");

    rig.handle(41, Some("/cancel")).await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.opencode.interrupt_requests()[0].target,
        format!("/api/session/{session_id}/interrupt?resume=false")
    );
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![CANCEL_REQUESTED_REPLY.to_owned()]
    );
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        0
    );
    assert_eq!(rig.run(1).status, RunStatus::Running);

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted");
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert_eq!(rig.telegram.sent_texts().len(), 2);
    assert_eq!(rig.telegram.sent_texts()[1], RUN_ABORTED_NOTICE);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    // `/stop` alias follows the same active-run path.
    rig.handle(42, Some("second")).await;
    rig.handle(43, Some("/stop")).await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 2);
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(CANCEL_REQUESTED_REPLY)
    );
}

#[tokio::test]
async fn cancel_interrupt_failure_leaves_run_and_queue_unchanged() {
    let rig = DialogueRig::new().await;
    rig.handle(44, Some("first")).await;
    let session_id = rig.session().expect("session");
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "kept queued".to_owned(),
            prompt_message_id: "msg_kept".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue");
    rig.opencode.fail_interrupt(503);

    rig.handle(45, Some("/cancel")).await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![crate::dialogue::CANCEL_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

#[tokio::test]
async fn concurrent_success_event_and_reconcile_start_queued_prompt_once_and_deliver_once() {
    let rig = DialogueRig::new().await;
    rig.handle(47, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "queued once".to_owned(),
            prompt_message_id: "msg_queued_once".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue");
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.opencode.set_active_sessions(&[]);
    let event = execution_event("session.execution.succeeded", &session_id);

    let (event_result, reconcile_result) = tokio::join!(
        rig.dialogue.handle_server_event(&event),
        rig.dialogue.reconcile()
    );
    event_result.expect("success handler");
    reconcile_result.expect("reconcile");

    assert_eq!(
        rig.telegram.sent_texts(),
        vec!["MOCK_TEXT: hello from mock".to_owned()]
    );
    assert_eq!(rig.run(1).status, RunStatus::Done);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1].json()["id"], json!("msg_queued_once"));
    assert_eq!(prompts[1].json()["text"], json!("queued once"));
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        0
    );
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
    assert_eq!(active[0].status, RunStatus::Running);
}

#[tokio::test]
async fn queued_prompt_failure_marks_failed_notifies_and_stops_chain() {
    let rig = DialogueRig::new().await;
    rig.handle(46, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    for (index, (text, priority)) in [("queued one", 0), ("queued two", 0)]
        .into_iter()
        .enumerate()
    {
        lock_store(&rig.store)
            .enqueue_prompt(&NewQueuedPrompt {
                chat_id: CHAT_ID,
                session_id: session_id.clone(),
                prompt_text: text.to_owned(),
                prompt_message_id: format!("msg_queued_{index}"),
                priority,
                created_at: MESSAGE_DATE + index as i64,
            })
            .expect("enqueue");
    }
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.opencode.fail_prompt(500);

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.run(2).status, RunStatus::Failed);
    assert!(rig.active_runs().is_empty());
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(
        prompts.len(),
        2,
        "initial prompt + one failed queued attempt, no retry or further auto-start"
    );
    assert_eq!(prompts[1].json()["text"], json!("queued one"));
    assert_eq!(prompts[1].json()["id"], json!("msg_queued_0"));
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![FINAL_ANSWER.to_owned(), PROMPT_FAILED_REPLY.to_owned()]
    );
}

#[tokio::test]
async fn prompt_failure_marks_run_failed_and_replies_without_retry() {
    let rig = DialogueRig::new().await;
    rig.opencode.fail_prompt(500);
    rig.handle(40, Some("please run")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![PROMPT_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);
}

#[tokio::test]
async fn status_online_reports_version_and_active_run_states() {
    let rig = DialogueRig::new().await;
    rig.handle(50, Some("/status")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            "GhostLink is running.\nOpenCode: connected (version 2.7.0)\nActive run: none"
                .to_owned()
        ]
    );
    assert!(rig.opencode.session_create_requests().is_empty());

    rig.handle(51, Some("work")).await;
    rig.handle(52, Some("/status")).await;
    let run = rig.active_runs()[0].clone();
    assert!(
        lock_store(&rig.store)
            .transition_run(run.id, RunStatus::AwaitingInput, MESSAGE_DATE + 1)
            .expect("awaiting input")
    );
    rig.handle(53, Some("/status")).await;
    assert!(
        lock_store(&rig.store)
            .transition_run(run.id, RunStatus::Running, MESSAGE_DATE + 2)
            .expect("running again")
    );
    assert!(
        lock_store(&rig.store)
            .transition_run(run.id, RunStatus::Done, MESSAGE_DATE + 3)
            .expect("done")
    );
    rig.handle(54, Some("/status")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            "GhostLink is running.\nOpenCode: connected (version 2.7.0)\nActive run: none".to_owned(),
            "GhostLink is running.\nOpenCode: connected (version 2.7.0)\nActive run: running".to_owned(),
            "GhostLink is running.\nOpenCode: connected (version 2.7.0)\nActive run: awaiting input".to_owned(),
            "GhostLink is running.\nOpenCode: connected (version 2.7.0)\nActive run: none".to_owned(),
        ]
    );
    let health_requests = rig
        .opencode
        .requests_matching("GET", |path| path == "/api/info");
    assert_eq!(health_requests.len(), 4);
}

#[tokio::test]
async fn status_reports_unavailable_on_health_error() {
    let rig = DialogueRig::new().await;
    rig.opencode.set_health_error(503);
    rig.handle(55, Some("/status")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec!["GhostLink is running.\nOpenCode: unavailable\nActive run: none".to_owned()]
    );
}

#[tokio::test]
async fn status_works_when_opencode_is_offline_and_shows_active_run() {
    let telegram = MockTelegram::start().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let address = listener.local_addr().expect("listener address");
    drop(listener);
    let url = Url::parse(&format!("http://{address}/")).expect("parse closed port URL");
    let opencode = OpencodeClient::new(
        url,
        Redacted::new("not-a-real-password".to_owned()),
        Duration::from_millis(500),
    )
    .expect("build offline client");
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
    let dialogue = Arc::new(Dialogue::new(
        Arc::new(telegram.client()),
        Arc::new(opencode),
        Arc::clone(&store),
        PathBuf::from(PROJECT_DIR),
        300,
    ));
    {
        let store = lock_store(&store);
        store.set_session(CHAT_ID, "ses_offline").expect("session");
        store
            .create_run(CHAT_ID, "ses_offline", Some("msg_offline"), MESSAGE_DATE)
            .expect("run");
    }

    dialogue
        .handle_update(&accepted_update(56, OWNER_ID, CHAT_ID, Some("/status")))
        .await
        .expect("status offline");

    assert_eq!(
        telegram.sent_texts(),
        vec!["GhostLink is running.\nOpenCode: unavailable\nActive run: running".to_owned()]
    );
}

#[tokio::test]
async fn success_event_fetches_messages_delivers_answer_and_marks_done_once() {
    let rig = DialogueRig::new().await;
    rig.handle(60, Some("hello")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("handle success event");

    assert_eq!(rig.telegram.sent_texts(), vec![FINAL_ANSWER.to_owned()]);
    let sent = rig.telegram.sent_messages();
    assert_eq!(sent[0]["chat_id"], json!(CHAT_ID));
    assert_eq!(rig.messages_requests(&session_id), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Done);
    let prompts_after_delivery = rig.opencode.prompt_requests().len();

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("duplicate success event");
    rig.dialogue.reconcile().await.expect("reconcile");

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![FINAL_ANSWER.to_owned()],
        "final answer must be delivered exactly once"
    );
    assert_eq!(rig.messages_requests(&session_id), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), prompts_after_delivery);
}

#[tokio::test]
async fn success_event_finalizes_awaiting_input_run() {
    let rig = DialogueRig::new().await;
    rig.handle(61, Some("hello")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    assert!(
        lock_store(&rig.store)
            .transition_run(1, RunStatus::AwaitingInput, MESSAGE_DATE + 1)
            .expect("awaiting input")
    );

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("handle success event");

    assert_eq!(rig.telegram.sent_texts(), vec![FINAL_ANSWER.to_owned()]);
    assert_eq!(rig.run(1).status, RunStatus::Done);
}

#[tokio::test]
async fn failure_and_interrupted_events_mark_terminal_and_notify_once() {
    let failed_rig = DialogueRig::new().await;
    failed_rig.handle(62, Some("fail")).await;
    let failed_session = failed_rig.session().expect("session");
    failed_rig
        .dialogue
        .handle_server_event(&execution_event(
            "session.execution.failed",
            &failed_session,
        ))
        .await
        .expect("failed event");
    assert_eq!(
        failed_rig.telegram.sent_texts(),
        vec![RUN_FAILED_NOTICE.to_owned()]
    );
    assert!(failed_rig.active_runs().is_empty());
    assert_eq!(failed_rig.run(1).status, RunStatus::Failed);
    assert_eq!(failed_rig.messages_requests(&failed_session), 0);
    failed_rig
        .dialogue
        .handle_server_event(&execution_event(
            "session.execution.failed",
            &failed_session,
        ))
        .await
        .expect("duplicate failed event");
    assert_eq!(failed_rig.telegram.sent_texts().len(), 1);

    let aborted_rig = DialogueRig::new().await;
    aborted_rig.handle(63, Some("cancel")).await;
    let aborted_session = aborted_rig.session().expect("session");
    aborted_rig
        .dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &aborted_session,
        ))
        .await
        .expect("interrupted event");
    assert_eq!(
        aborted_rig.telegram.sent_texts(),
        vec![RUN_ABORTED_NOTICE.to_owned()]
    );
    assert!(aborted_rig.active_runs().is_empty());
    assert_eq!(aborted_rig.run(1).status, RunStatus::Aborted);
    aborted_rig
        .dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &aborted_session,
        ))
        .await
        .expect("duplicate interrupted event");
    assert_eq!(aborted_rig.telegram.sent_texts().len(), 1);
}

#[tokio::test]
async fn success_event_without_assistant_text_sends_fallback_and_marks_failed() {
    let rig = DialogueRig::new().await;
    rig.handle(64, Some("hello")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    rig.opencode.set_messages(
        &session_id,
        json!([
            { "id": "msg_idle", "type": "idle", "outcome": "succeeded" },
            { "id": prompt_id, "type": "user", "text": "hello" }
        ]),
    );

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![RUN_NO_ANSWER_NOTICE.to_owned()]
    );
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);
}

#[tokio::test]
async fn reconcile_delivers_pending_answer_without_reprompt_and_does_not_resend() {
    let rig = DialogueRig::new().await;
    rig.prepare_active_run(CHAT_ID, "ses_existing", "msg_existing");
    rig.opencode
        .set_messages("ses_existing", success_messages_for_prompt("msg_existing"));

    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.opencode.session_create_requests().len(), 0);
    assert_eq!(rig.telegram.sent_texts(), vec![FINAL_ANSWER.to_owned()]);
    assert_eq!(rig.messages_requests("ses_existing"), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Done);

    rig.dialogue.reconcile().await.expect("second reconcile");
    assert_eq!(rig.telegram.sent_texts(), vec![FINAL_ANSWER.to_owned()]);
    assert_eq!(rig.messages_requests("ses_existing"), 1);
    assert!(rig.opencode.prompt_requests().is_empty());
    let active_requests = rig
        .opencode
        .requests_matching("GET", |path| path == "/api/session/active");
    assert_eq!(active_requests.len(), 1);
}

#[tokio::test]
async fn reconcile_leaves_backend_active_run_untouched() {
    let rig = DialogueRig::new().await;
    rig.prepare_active_run(CHAT_ID, "ses_running", "msg_existing");
    rig.opencode.set_active_sessions(&["ses_running"]);

    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(rig.telegram.sent_texts().is_empty());
    assert_eq!(rig.messages_requests("ses_running"), 0);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.run(1).status, RunStatus::Running);
}

#[tokio::test]
async fn reconcile_marks_incomplete_partial_run_failed_without_replay() {
    let rig = DialogueRig::new().await;
    rig.prepare_active_run(CHAT_ID, "ses_partial", "msg_existing");
    rig.opencode.set_messages(
        "ses_partial",
        json!([
            {
                "id": "msg_gen_restart_partial",
                "type": "assistant",
                "content": [{ "type": "text", "text": "" }],
                "time": { "created": 1, "firstToken": 2 }
            },
            { "id": "msg_existing", "type": "user", "text": "Run before crash" }
        ]),
    );

    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE.to_owned()]
    );
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);

    rig.dialogue.reconcile().await.expect("second reconcile");
    assert_eq!(rig.telegram.sent_texts().len(), 1);
}

#[tokio::test]
async fn reconcile_finalizes_failed_and_interrupted_sessions_for_multiple_chats() {
    let rig = DialogueRig::new().await;
    rig.prepare_active_run(CHAT_ID, "ses_failed", "msg_failed");
    {
        let store = lock_store(&rig.store);
        store
            .set_session(OTHER_CHAT_ID, "ses_interrupted")
            .expect("other session");
        store
            .create_run(
                OTHER_CHAT_ID,
                "ses_interrupted",
                Some("msg_interrupted"),
                MESSAGE_DATE,
            )
            .expect("other run");
    }
    rig.opencode.set_messages(
        "ses_failed",
        json!([
            { "id": "msg_idle_f", "type": "idle", "outcome": "failed" },
            {
                "id": "msg_a_f",
                "type": "assistant",
                "content": [],
                "error": { "type": "provider", "message": "sensitive backend detail" }
            },
            { "id": "msg_failed", "type": "user", "text": "fail" }
        ]),
    );
    rig.opencode.set_messages(
        "ses_interrupted",
        json!([
            { "id": "msg_idle_i", "type": "idle", "outcome": "interrupted" },
            {
                "id": "msg_a_i",
                "type": "assistant",
                "content": [{ "type": "text", "text": "partial" }],
                "error": { "type": "aborted", "message": "Step interrupted" }
            },
            { "id": "msg_interrupted", "type": "user", "text": "cancel" }
        ]),
    );

    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    let sent = rig.telegram.sent_messages();
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().any(|message| {
        message["chat_id"] == json!(CHAT_ID) && message["text"] == json!(RUN_FAILED_NOTICE)
    }));
    assert!(sent.iter().any(|message| {
        message["chat_id"] == json!(OTHER_CHAT_ID) && message["text"] == json!(RUN_ABORTED_NOTICE)
    }));
    for message in &sent {
        let rendered = message.to_string();
        assert!(!rendered.contains("sensitive backend detail"), "{rendered}");
    }
    let runs = lock_store(&rig.store).active_runs().expect("active runs");
    assert!(runs.is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);
    // The other run is the second row created in the fresh store.
    assert_eq!(
        lock_store(&rig.store)
            .get_run(2)
            .expect("get run")
            .expect("run")
            .status,
        RunStatus::Aborted
    );
}

#[tokio::test]
async fn reconcile_skips_when_active_sessions_query_fails() {
    let rig = DialogueRig::new().await;
    rig.prepare_active_run(CHAT_ID, "ses_unknown", "msg_existing");
    rig.opencode.set_active_error(500);

    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(rig.telegram.sent_texts().is_empty());
    assert_eq!(rig.messages_requests("ses_unknown"), 0);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.active_runs().len(), 1);
}

#[tokio::test]
async fn events_and_unknown_kinds_for_unrelated_sessions_are_ignored() {
    let rig = DialogueRig::new().await;
    let unknown_kind: ServerEvent = serde_json::from_value(json!({
        "id": "evt_unknown",
        "type": "session.something.new",
        "data": { "sessionID": "ses_other" }
    }))
    .expect("parse unknown event");
    rig.dialogue
        .handle_server_event(&unknown_kind)
        .await
        .expect("unknown kind ignored");
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", "ses_other"))
        .await
        .expect("unknown session ignored");
    let no_session_id: ServerEvent = serde_json::from_value(json!({
        "id": "evt_bad",
        "type": "session.execution.succeeded",
        "data": {}
    }))
    .expect("parse event without session id");
    rig.dialogue
        .handle_server_event(&no_session_id)
        .await
        .expect("missing session ignored");

    assert!(rig.telegram.sent_texts().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn long_final_answer_is_split_into_telegram_safe_chunks() {
    let rig = DialogueRig::new().await;
    rig.handle(70, Some("long answer")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    let answer = "слово ".repeat(1200);
    rig.opencode.set_messages(
        &session_id,
        json!([
            { "id": "msg_idle", "type": "idle", "outcome": "succeeded" },
            {
                "id": "msg_a",
                "type": "assistant",
                "content": [{ "type": "text", "text": answer }],
                "finish": "stop"
            },
            { "id": prompt_id, "type": "user", "text": "long answer" }
        ]),
    );

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    let texts = rig.telegram.sent_texts();
    assert!(texts.len() >= 2, "long answer must be chunked");
    for chunk in &texts {
        assert!(
            utf16_len(chunk) <= TELEGRAM_SAFE_MESSAGE_UTF16_UNITS,
            "chunk exceeds safe Telegram budget: {} units",
            utf16_len(chunk)
        );
    }
    let sent = rig.telegram.sent_messages();
    assert!(
        sent.iter()
            .all(|message| message["parse_mode"] == json!(FORMATTED_PARSE_MODE))
    );
    // Markdown formatting trims the boundary space at the end of each chunk;
    // joining with a space reconstructs the original words across messages.
    assert_eq!(texts.join(" "), answer.trim());
    assert_eq!(rig.run(1).status, RunStatus::Done);
}

#[tokio::test]
async fn final_delivery_failure_keeps_run_active_and_reconcile_retries_without_prompt() {
    let rig = DialogueRig::new().await;
    rig.handle(71, Some("hello")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    rig.telegram.fail_next_send(500, "temporary failure");

    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event with failed delivery");

    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.telegram.sent_messages().len(), 1);

    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    rig.dialogue
        .reconcile()
        .await
        .expect("reconcile while still active");
    assert_eq!(rig.active_runs().len(), 1, "backend still active in mock");
    assert_eq!(rig.telegram.sent_messages().len(), 1);
    rig.opencode.set_active_sessions(&[]);
    rig.dialogue
        .reconcile()
        .await
        .expect("reconcile after completion");
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let successful = rig
        .telegram
        .sent_messages()
        .into_iter()
        .filter(|message| message["text"] == json!(FINAL_ANSWER))
        .count();
    assert_eq!(
        successful, 2,
        "one failed attempt and one successful delivery"
    );

    rig.dialogue.reconcile().await.expect("idle reconcile");
    assert_eq!(rig.telegram.sent_messages().len(), 2);
}

#[test]
fn classify_turn_handles_fixtures_and_partial_messages() {
    let messages: Vec<ghost_link_opencode::SessionMessage> =
        serde_json::from_value(success_messages_for_prompt("msg_test_1"))
            .expect("decode messages fixture");
    assert_eq!(
        classify_turn(&messages, Some("msg_test_1")),
        RunOutcome::Succeeded(Some(FINAL_ANSWER.to_owned()))
    );
    assert_eq!(
        classify_turn(&messages, Some("msg_other")),
        RunOutcome::Incomplete,
        "a newer run must not reuse an older turn's answer"
    );
    assert_eq!(
        classify_turn(&messages, None),
        RunOutcome::Succeeded(Some(FINAL_ANSWER.to_owned()))
    );

    let decode = |value: Value| -> Vec<ghost_link_opencode::SessionMessage> {
        serde_json::from_value(value).expect("decode messages")
    };

    assert_eq!(
        classify_turn(
            &decode(json!([
                { "id": "idle", "type": "idle", "outcome": "interrupted" },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Aborted
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                { "id": "idle", "type": "idle", "outcome": "failed" },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Failed
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                {
                    "id": "a",
                    "type": "assistant",
                    "content": [{ "type": "text", "text": "partial" }],
                    "error": { "type": "aborted", "message": "Step interrupted" }
                },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Aborted
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                {
                    "id": "a",
                    "type": "assistant",
                    "content": [],
                    "error": { "type": "provider", "message": "boom" }
                },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Failed
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                {
                    "id": "a",
                    "type": "assistant",
                    "content": [],
                    "finish": "error"
                },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Failed
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                { "id": "a", "type": "assistant", "content": [] },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Incomplete
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                { "id": "a", "type": "assistant", "content": [], "finish": "stop" },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Succeeded(None)
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                {
                    "id": "a",
                    "type": "assistant",
                    "content": [{ "type": "text", "text": "done" }],
                    "finish": "stop"
                },
                { "id": "u", "type": "user", "text": "x" }
            ])),
            None
        ),
        RunOutcome::Succeeded(Some("done".to_owned()))
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                { "id": "idle", "type": "idle", "outcome": "succeeded" },
                {
                    "id": "a_new",
                    "type": "assistant",
                    "content": [{ "type": "text", "text": "new" }],
                    "finish": "stop"
                },
                { "id": "u_new", "type": "user", "text": "second" },
                { "id": "idle_old", "type": "idle", "outcome": "succeeded" },
                {
                    "id": "a_old",
                    "type": "assistant",
                    "content": [{ "type": "text", "text": "old" }],
                    "finish": "stop"
                },
                { "id": "u_old", "type": "user", "text": "first" }
            ])),
            Some("u_new")
        ),
        RunOutcome::Succeeded(Some("new".to_owned()))
    );
    assert_eq!(
        classify_turn(
            &decode(json!([
                { "id": "idle", "type": "idle", "outcome": "succeeded" },
                { "id": "u_old", "type": "user", "text": "first" }
            ])),
            Some("msg_never_delivered")
        ),
        RunOutcome::Incomplete
    );
    assert_eq!(
        classify_turn(
            &decode(json!([{ "id": "idle", "type": "idle", "outcome": "succeeded" }])),
            Some("msg_missing_user")
        ),
        RunOutcome::Incomplete
    );
}

#[test]
fn split_message_handles_empty_short_exact_long_unicode_and_newlines() {
    assert!(split_message("", 4096).is_empty());
    assert_eq!(split_message("short", 10), vec!["short".to_owned()]);
    let exact = "a".repeat(10);
    assert_eq!(split_message(&exact, 10), vec![exact.clone()]);

    let long = "a".repeat(25);
    let chunks = split_message(&long, 10);
    assert_eq!(
        chunks,
        vec![
            "aaaaaaaaaa".to_owned(),
            "aaaaaaaaaa".to_owned(),
            "aaaaa".to_owned()
        ]
    );
    assert_eq!(chunks.concat(), long);

    let unicode = "привет🙂".repeat(20);
    let chunks = split_message(&unicode, 7);
    assert!(chunks.len() > 1);
    for chunk in &chunks {
        assert!(chunk.chars().count() <= 7);
    }
    assert_eq!(chunks.concat(), unicode);

    assert_eq!(
        split_message("aaaa\nbbbb", 7),
        vec!["aaaa\n".to_owned(), "bbbb".to_owned()]
    );
    assert_eq!(
        split_message("abc", 0),
        vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
    );
}

#[tokio::test]
async fn final_answer_is_formatted_as_safe_telegram_html() {
    let rig = DialogueRig::new().await;
    rig.handle(100, Some("hello")).await;
    let session_id = rig.session().expect("session");
    let answer = "**Bold** and *italic* with `a < b & c`\n\n- one\n- two\n\n[docs](https://example.com/a?x=1&y=2) [bad](javascript:alert(1))";
    rig.complete_with_answer(&session_id, answer).await;

    let sent = rig.telegram.sent_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["chat_id"], json!(CHAT_ID));
    assert_eq!(sent[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert_eq!(
        sent[0]["text"],
        json!(
            "<b>Bold</b> and <i>italic</i> with <code>a &lt; b &amp; c</code>\n\n• one\n• two\n\n<a href=\"https://example.com/a?x=1&amp;y=2\">docs</a> bad"
        )
    );
    assert_balanced_telegram_html(sent[0]["text"].as_str().expect("text"));
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn html_parse_rejection_falls_back_to_plain_once_without_duplicates() {
    let rig = DialogueRig::new().await;
    rig.handle(101, Some("hello")).await;
    let session_id = rig.session().expect("session");
    rig.telegram.fail_next_send(
        400,
        "Bad Request: can't parse entities: Unsupported start tag",
    );

    rig.complete_with_answer(&session_id, "**bold**").await;

    let sent = rig.telegram.sent_messages();
    assert_eq!(
        sent.len(),
        2,
        "one rejected HTML attempt and one plain send"
    );
    assert_eq!(sent[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert_eq!(sent[0]["text"], json!("<b>bold</b>"));
    assert!(sent[1].get("parse_mode").is_none());
    assert_eq!(sent[1]["text"], json!("**bold**"));
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

#[tokio::test]
async fn multi_chunk_html_rejection_falls_back_for_remaining_chunks() {
    let rig = DialogueRig::new().await;
    rig.handle(102, Some("hello")).await;
    let session_id = rig.session().expect("session");
    let answer = format!("**bold start**\n\n{}", "tail ".repeat(900));
    assert!(utf16_len(&answer) > TELEGRAM_SAFE_MESSAGE_UTF16_UNITS);
    assert!(utf16_len(&answer) < DOCUMENT_THRESHOLD_UTF16_UNITS);
    rig.telegram
        .fail_next_send(400, "Bad Request: can't parse entities: bad tag");

    rig.complete_with_answer(&session_id, &answer).await;

    let sent = rig.telegram.sent_messages();
    assert!(sent.len() >= 4, "failed HTML + several plain chunks");
    assert_eq!(sent[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert_eq!(sent[0]["text"], json!("<b>bold start</b>"));
    assert!(sent[1].get("parse_mode").is_none());
    assert_eq!(sent[1]["text"], json!("**bold start**\n\n"));
    for message in sent.iter().skip(2) {
        assert!(message.get("parse_mode").is_none());
        let text = message["text"].as_str().expect("text");
        assert!(!text.contains("<b>"), "later chunk must stay plain: {text}");
        assert!(utf16_len(text) <= TELEGRAM_SAFE_MESSAGE_UTF16_UNITS);
    }
    assert_eq!(rig.run(1).status, RunStatus::Done);
}

#[tokio::test]
async fn non_parse_400_html_error_propagates_and_keeps_run_active() {
    let rig = DialogueRig::new().await;
    rig.handle(103, Some("hello")).await;
    let session_id = rig.session().expect("session");
    rig.telegram
        .fail_next_send(400, "Bad Request: chat not found");

    rig.complete_with_answer(&session_id, "**bold**").await;

    let sent = rig.telegram.sent_messages();
    assert_eq!(sent.len(), 1, "must not retry as plain text");
    assert_eq!(sent[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.active_runs().len(), 1);
}

#[tokio::test]
async fn oversized_answer_is_sent_as_markdown_document_with_caption() {
    let rig = DialogueRig::new().await;
    rig.handle(104, Some("big")).await;
    let session_id = rig.session().expect("session");
    let answer = format!("# Big\n\n{}", "x".repeat(DOCUMENT_THRESHOLD_UTF16_UNITS));
    assert!(utf16_len(&answer) > DOCUMENT_THRESHOLD_UTF16_UNITS);

    rig.complete_with_answer(&session_id, &answer).await;

    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    let document = &documents[0];
    assert_eq!(document.chat_id, CHAT_ID);
    assert_eq!(document.filename, RESPONSE_DOCUMENT_FILENAME);
    assert_eq!(document.content_type, "text/markdown");
    assert_eq!(document.bytes, answer.as_bytes());
    assert_eq!(document.caption.as_deref(), Some(RESPONSE_DOCUMENT_CAPTION));
    assert_eq!(document.parse_mode, None);
    assert!(
        rig.telegram.sent_messages().is_empty(),
        "large answer must not also be chunked"
    );
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn document_upload_failure_falls_back_to_chunked_formatted_text() {
    let rig = DialogueRig::new().await;
    rig.handle(105, Some("big fallback")).await;
    let session_id = rig.session().expect("session");
    let answer = "x".repeat(DOCUMENT_THRESHOLD_UTF16_UNITS + 10);
    rig.telegram
        .fail_next_document(500, "temporary document upload failure");

    rig.complete_with_answer(&session_id, &answer).await;

    let document_requests = rig
        .telegram
        .requests()
        .into_iter()
        .filter(|request| request.path() == "/bottest-token/sendDocument")
        .count();
    assert_eq!(document_requests, 1);
    let sent = rig.telegram.sent_messages();
    assert!(sent.len() >= 4, "12010 units must become at least 4 chunks");
    let mut joined = String::new();
    for message in &sent {
        assert_eq!(message["chat_id"], json!(CHAT_ID));
        assert_eq!(message["parse_mode"], json!(FORMATTED_PARSE_MODE));
        let text = message["text"].as_str().expect("text");
        assert!(utf16_len(text) <= TELEGRAM_SAFE_MESSAGE_UTF16_UNITS);
        assert_balanced_telegram_html(text);
        joined.push_str(text);
    }
    assert_eq!(joined, answer);
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn multi_chunk_answer_crossing_code_fence_has_valid_complete_html() {
    let rig = DialogueRig::new().await;
    rig.handle(106, Some("code")).await;
    let session_id = rig.session().expect("session");
    let code_line = "let x = 1; ".repeat(400);
    let answer = format!("Intro **bold**\n\n```rust\n{code_line}\n```\n\nOutro");
    assert!(utf16_len(&answer) < DOCUMENT_THRESHOLD_UTF16_UNITS);

    rig.complete_with_answer(&session_id, &answer).await;

    let sent = rig.telegram.sent_messages();
    assert!(sent.len() >= 3);
    let mut code_openings = 0usize;
    let mut code_text = String::new();
    for message in &sent {
        assert_eq!(message["parse_mode"], json!(FORMATTED_PARSE_MODE));
        let html = message["text"].as_str().expect("text");
        assert_balanced_telegram_html(html);
        assert!(!html.contains("```"), "fence leaked into HTML: {html}");
        let opening = "<pre><code class=\"language-rust\">";
        code_openings += html.matches(opening).count();
        let mut rest = html;
        while let Some(start) = rest.find(opening) {
            let after = &rest[start + opening.len()..];
            let end = after.find("</code></pre>").expect("code block close");
            // Hard splits inside a code line add a newline before the
            // synthetic closing fence; remove only those added newlines.
            code_text.push_str(&after[..end].replace('\n', ""));
            rest = &after[end + "</code></pre>".len()..];
        }
    }
    assert!(
        code_openings >= 2,
        "code block crossing chunks must be closed and reopened"
    );
    assert_eq!(
        code_text, code_line,
        "all code content must remain across formatted chunks"
    );
    assert!(sent.iter().any(|message| {
        message["text"]
            .as_str()
            .is_some_and(|text| text.contains("<b>Intro</b>") || text.contains("Intro"))
    }),);
    assert!(sent.iter().any(|message| {
        message["text"]
            .as_str()
            .is_some_and(|text| text.contains("Outro"))
    }));
    assert_eq!(rig.run(1).status, RunStatus::Done);
}

#[tokio::test]
async fn queued_prompt_final_answer_is_formatted_html() {
    let rig = DialogueRig::new().await;
    rig.handle(107, Some("first")).await;
    let session_id = rig.session().expect("session");
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "queued prompt".to_owned(),
            prompt_message_id: "msg_queued_formatted".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue");

    rig.complete_with_answer(&session_id, "first answer").await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.run(2).status, RunStatus::Running);
    assert_eq!(rig.opencode.prompt_requests().len(), 2);

    rig.complete_with_answer(&session_id, "**queued answer**")
        .await;

    let sent = rig.telegram.sent_messages();
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert_eq!(sent[0]["text"], json!("first answer"));
    assert_eq!(sent[1]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert_eq!(sent[1]["text"], json!("<b>queued answer</b>"));
    assert_eq!(rig.run(2).status, RunStatus::Done);
    assert!(rig.active_runs().is_empty());
}

fn permission_asked_event(
    request_id: &str,
    session_id: &str,
    action: &str,
    resources: &[&str],
    save: &[&str],
) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_perm_asked",
        "type": "permission.asked",
        "location": { "directory": PROJECT_DIR },
        "data": {
            "id": request_id,
            "sessionID": session_id,
            "action": action,
            "resources": resources,
            "save": save
        }
    }))
    .expect("parse permission.asked event")
}

fn permission_replied_event(session_id: &str, request_id: &str, reply: &str) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_perm_replied",
        "type": "permission.replied",
        "data": {
            "sessionID": session_id,
            "requestID": request_id,
            "reply": reply
        }
    }))
    .expect("parse permission.replied event")
}

fn button_data(keyboard: &Value, text: &str) -> String {
    keyboard["inline_keyboard"]
        .as_array()
        .expect("inline keyboard rows")
        .iter()
        .flat_map(|row| row.as_array().expect("inline keyboard row"))
        .find(|button| button["text"].as_str() == Some(text))
        .unwrap_or_else(|| panic!("button {text:?} not found in {keyboard}"))["callback_data"]
        .as_str()
        .expect("callback data")
        .to_owned()
}

fn permission_pending(rig: &DialogueRig, key: &str) -> PendingAction {
    lock_store(&rig.store)
        .get_pending_action(key)
        .expect("get pending action")
        .expect("pending action exists")
}

async fn assert_edit_removed_keyboard(rig: &DialogueRig, chat_id: i64, message_id: i64) {
    let edits = rig.telegram.edit_markup_requests();
    assert!(
        edits.iter().any(|edit| {
            edit["chat_id"] == json!(chat_id)
                && edit["message_id"] == json!(message_id)
                && edit["reply_markup"] == json!({ "inline_keyboard": [] })
        }),
        "missing keyboard removal for message {message_id}: {edits:?}"
    );
}

#[tokio::test]
async fn permission_asked_renders_full_escaped_request_buttons_and_pending_action() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event: ServerEvent = serde_json::from_value(json!({
        "id": "evt_perm_1",
        "type": "permission.asked",
        "location": { "directory": PROJECT_DIR },
        "data": {
            "id": "per_1",
            "sessionID": session_id,
            "action": "shell",
            "resources": ["printf '<b>&%s</b>'"],
            "save": ["printf *"],
            "metadata": { "description": "run <tag> & inspect" }
        }
    }))
    .expect("parse event");
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("handle permission.asked");

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["parse_mode"], json!("HTML"));
    let text = keyboards[0]["text"].as_str().expect("permission text");
    assert!(text.contains("Action: <code>shell</code>"), "{text}");
    assert!(
        text.contains(&format!("Working directory: <code>{PROJECT_DIR}</code>")),
        "{text}"
    );
    assert!(
        text.contains("Command:\n<pre>printf '&lt;b&gt;&amp;%s&lt;/b&gt;'</pre>"),
        "{text}"
    );
    assert!(text.contains("Always allow: shell printf *"), "{text}");
    assert!(text.contains("Details:"), "{text}");
    assert!(
        text.contains("run &lt;tag&gt; &amp; inspect"),
        "metadata must be HTML-escaped: {text}"
    );
    assert!(
        !text.contains("<b>&"),
        "raw command HTML must be escaped: {text}"
    );
    assert!(!text.contains("run <tag>"), "{text}");

    let keyboard = &keyboards[0]["reply_markup"];
    let once = button_data(keyboard, PERMISSION_ONCE_BUTTON_TEXT);
    let always = button_data(keyboard, PERMISSION_ALWAYS_BUTTON_TEXT);
    let deny = button_data(keyboard, PERMISSION_DENY_BUTTON_TEXT);
    assert!(once.starts_with("po:"));
    assert!(always.starts_with("pa:"));
    assert!(deny.starts_with("pd:"));
    let key = once.strip_prefix("po:").expect("once key");
    assert_eq!(always.strip_prefix("pa:"), Some(key));
    assert_eq!(deny.strip_prefix("pd:"), Some(key));
    assert_eq!(key.len(), 32);

    let pending = permission_pending(&rig, key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_PERMISSION_CHOICE);
    assert_eq!(pending.chat_id, CHAT_ID);
    assert_eq!(pending.from_id, OWNER_ID);
    assert_eq!(pending.session_id.as_deref(), Some(session_id.as_str()));
    assert_eq!(pending.prompt_text, "");
    assert!(pending.message_id.is_some_and(|id| id > 0));
    assert_eq!(pending.expires_at - pending.created_at, 300);
    assert_eq!(pending.consumed_at, None);
    let permission = pending.permission.as_ref().expect("permission context");
    assert_eq!(permission.request_id, "per_1");
    assert_eq!(permission.action, "shell");
    assert_eq!(permission.resources, ["printf '<b>&%s</b>'"]);
    assert_eq!(permission.save, ["printf *"]);
    let debug = format!("{pending:?}");
    assert!(debug.contains("[REDACTED]"), "{debug}");
    assert!(!debug.contains(key), "{debug}");
    assert!(!debug.contains("<b>&%s"), "{debug}");
    assert!(!debug.contains("printf *"), "{debug}");

    // Duplicate delivery of the same permission request does not duplicate UI.
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("duplicate event ignored");
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_permission_actions()
            .expect("list pending")
            .len(),
        1
    );

    // Unknown sessions and malformed payloads are ignored safely.
    let unknown = permission_asked_event("per_unknown", "ses_missing", "shell", &["ls"], &["ls *"]);
    rig.dialogue
        .handle_server_event(&unknown)
        .await
        .expect("unknown session ignored");
    let malformed: ServerEvent = serde_json::from_value(json!({
        "id": "evt_bad",
        "type": "permission.asked",
        "data": { "unexpected": "sensitive payload" }
    }))
    .expect("parse malformed event");
    rig.dialogue
        .handle_server_event(&malformed)
        .await
        .expect("malformed event ignored");
    let form: ServerEvent = serde_json::from_value(json!({
        "id": "evt_form",
        "type": "form.created",
        "data": { "form": { "id": "frm_1", "sessionID": session_id, "title": "secret question" } }
    }))
    .expect("parse form event");
    rig.dialogue
        .handle_server_event(&form)
        .await
        .expect("form event ignored for Phase 3.1");
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_permission_actions()
            .expect("list pending")
            .len(),
        1
    );
}

#[tokio::test]
async fn permission_once_callback_allows_once_removes_keyboard_and_rejects_double_or_unauthorized()
{
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event = permission_asked_event(
        "per_once",
        &session_id,
        "shell",
        &["printf 'spike-permission-ok\\n'"],
        &["printf *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("asked");
    let keyboard = rig
        .telegram
        .last_reply_markup()
        .expect("permission keyboard");
    let once_data = button_data(&keyboard, PERMISSION_ONCE_BUTTON_TEXT);
    let key = once_data.strip_prefix("po:").expect("po prefix").to_owned();
    let pending = permission_pending(&rig, &key);
    let message_id = pending.message_id.expect("stored message id");

    // Wrong prefix never consumes the permission action.
    let wrong_prefix = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&wrong_prefix)
        .await
        .expect("wrong prefix callback");
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert_eq!(permission_pending(&rig, &key).consumed_at, None);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );

    // Wrong user and wrong chat are rejected without consuming or calling OpenCode.
    for (from_id, chat_id) in [(OTHER_CHAT_ID as u64, CHAT_ID), (OWNER_ID, OTHER_CHAT_ID)] {
        let callback = accepted_callback(CallbackAction::PermissionOnce, &key, from_id, chat_id);
        rig.dialogue
            .handle_callback(&callback)
            .await
            .expect("unauthorized callback");
        assert!(rig.opencode.permission_reply_requests().is_empty());
        assert_eq!(permission_pending(&rig, &key).consumed_at, None);
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );
    }
    assert!(rig.telegram.edit_markup_requests().is_empty());

    let callback = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("once callback");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_once/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "once" }));
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(permission_pending(&rig, &key).consumed_at.is_some());

    // Double click never sends a second decision or another keyboard edit.
    let edits_before = rig.telegram.edit_markup_requests().len();
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("double click");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    assert_eq!(rig.telegram.edit_markup_requests().len(), edits_before);
}

#[tokio::test]
async fn permission_deny_rejects_clears_siblings_keyboards_and_cleans_best_effort() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    for (request_id, command, save) in [
        ("per_deny_a", "printf 'spike-two-a\\n'", "printf *"),
        ("per_deny_b", "printf 'spike-two-b\\n'", "printf *"),
    ] {
        let event = permission_asked_event(request_id, &session_id, "shell", &[command], &[save]);
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("asked");
    }
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 2);
    let key_a = button_data(&keyboards[0]["reply_markup"], PERMISSION_DENY_BUTTON_TEXT)
        .strip_prefix("pd:")
        .expect("pd prefix")
        .to_owned();
    let key_b = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po prefix")
        .to_owned();
    let message_a = permission_pending(&rig, &key_a).message_id.expect("msg a");
    let message_b = permission_pending(&rig, &key_b).message_id.expect("msg b");

    // Keyboard removal failure is best-effort and never blocks the decision.
    rig.telegram
        .fail_next_edit(400, "Bad Request: message to edit not found");
    let deny = accepted_callback(CallbackAction::PermissionDeny, &key_a, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&deny)
        .await
        .expect("deny callback");

    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_deny_a/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_DENIED_REPLY)
    );
    assert!(permission_pending(&rig, &key_a).consumed_at.is_some());
    assert!(permission_pending(&rig, &key_b).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_a).await;
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_b).await;

    // Sibling callbacks are locally invalidated and never reach OpenCode.
    let sibling_callback =
        accepted_callback(CallbackAction::PermissionOnce, &key_b, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&sibling_callback)
        .await
        .expect("sibling callback");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn permission_always_preview_shows_exact_rule_and_confirm_saves_always() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    for (request_id, command) in [
        ("per_always_a", "ls -la"),
        ("per_always_b", "cat README.md"),
    ] {
        let event = permission_asked_event(
            request_id,
            &session_id,
            "shell",
            &[command],
            &["ls *", "ls -la"],
        );
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("asked");
    }
    let initial_keyboards = rig.telegram.keyboard_messages();
    assert_eq!(initial_keyboards.len(), 2);
    let always_data = button_data(
        &initial_keyboards[0]["reply_markup"],
        PERMISSION_ALWAYS_BUTTON_TEXT,
    );
    let original_key = always_data
        .strip_prefix("pa:")
        .expect("pa prefix")
        .to_owned();
    let original_message = permission_pending(&rig, &original_key)
        .message_id
        .expect("message id");
    let sibling_key = button_data(
        &initial_keyboards[1]["reply_markup"],
        PERMISSION_ONCE_BUTTON_TEXT,
    )
    .strip_prefix("po:")
    .expect("po prefix")
    .to_owned();

    let always = accepted_callback(
        CallbackAction::PermissionAlways,
        &original_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&always)
        .await
        .expect("always preview");
    assert!(
        rig.opencode.permission_reply_requests().is_empty(),
        "Always must not decide before confirmation"
    );
    assert!(
        permission_pending(&rig, &original_key)
            .consumed_at
            .is_some()
    );
    assert_eq!(permission_pending(&rig, &sibling_key).consumed_at, None);
    assert_edit_removed_keyboard(&rig, CHAT_ID, original_message).await;
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_ALWAYS_CONFIRM_REPLY)
    );

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 3);
    let confirm_message = &keyboards[2];
    assert_eq!(confirm_message["parse_mode"], json!("HTML"));
    let confirm_text = confirm_message["text"].as_str().expect("confirm text");
    assert!(
        confirm_text.contains("Always allow: shell ls *"),
        "{confirm_text}"
    );
    assert!(
        confirm_text.contains("Always allow: shell ls -la"),
        "{confirm_text}"
    );
    let confirm_key = button_data(
        &confirm_message["reply_markup"],
        PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT,
    )
    .strip_prefix("ya:")
    .expect("ya prefix")
    .to_owned();
    let confirm_deny = button_data(
        &confirm_message["reply_markup"],
        PERMISSION_CONFIRM_DENY_BUTTON_TEXT,
    );
    assert_eq!(confirm_deny, format!("yn:{confirm_key}"));
    assert_ne!(confirm_key, original_key);
    let confirm_pending = permission_pending(&rig, &confirm_key);
    assert_eq!(
        confirm_pending.kind,
        PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM
    );
    assert_eq!(
        confirm_pending
            .permission
            .as_ref()
            .expect("permission")
            .request_id,
        "per_always_a"
    );
    assert!(confirm_pending.message_id.is_some());
    assert_eq!(confirm_pending.expires_at - confirm_pending.created_at, 300);

    // Clicking an original key after consumption is rejected.
    let reuse_original = accepted_callback(
        CallbackAction::PermissionOnce,
        &original_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&reuse_original)
        .await
        .expect("reused original");
    assert!(rig.opencode.permission_reply_requests().is_empty());

    let confirm = accepted_callback(
        CallbackAction::PermissionAlwaysConfirm,
        &confirm_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm always");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_always_a/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "always" }));
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_ALWAYS_ALLOWED_REPLY)
    );
    assert_edit_removed_keyboard(
        &rig,
        CHAT_ID,
        confirm_pending.message_id.expect("confirm message id"),
    )
    .await;
    assert!(permission_pending(&rig, &confirm_key).consumed_at.is_some());
    assert_eq!(
        permission_pending(&rig, &sibling_key).consumed_at,
        None,
        "Always confirmation must not clear unrelated sibling requests"
    );

    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("double confirm");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn permission_always_confirm_deny_rejects_and_clears_siblings() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    for request_id in ["per_always_deny_a", "per_always_deny_b"] {
        let event = permission_asked_event(
            request_id,
            &session_id,
            "edit",
            &["src/main.rs"],
            &["src/*"],
        );
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("asked");
    }
    let keyboards = rig.telegram.keyboard_messages();
    let key_a = button_data(&keyboards[0]["reply_markup"], PERMISSION_ALWAYS_BUTTON_TEXT)
        .strip_prefix("pa:")
        .expect("pa")
        .to_owned();
    let key_b = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let message_b = permission_pending(&rig, &key_b).message_id.expect("msg b");

    let always = accepted_callback(CallbackAction::PermissionAlways, &key_a, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&always)
        .await
        .expect("always preview");
    let confirm_keyboard = rig.telegram.last_reply_markup().expect("confirm keyboard");
    let confirm_key = button_data(&confirm_keyboard, PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT)
        .strip_prefix("ya:")
        .expect("ya")
        .to_owned();
    let confirm_message = permission_pending(&rig, &confirm_key)
        .message_id
        .expect("confirm message");
    let confirm_deny = accepted_callback(
        CallbackAction::PermissionAlwaysDeny,
        &confirm_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&confirm_deny)
        .await
        .expect("confirm deny");

    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_always_deny_a/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_DENIED_REPLY)
    );
    assert!(permission_pending(&rig, &confirm_key).consumed_at.is_some());
    assert!(permission_pending(&rig, &key_b).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, confirm_message).await;
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_b).await;

    let sibling = accepted_callback(CallbackAction::PermissionOnce, &key_b, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&sibling)
        .await
        .expect("sibling");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn permission_reply_failure_is_reported_without_retry_and_keyboard_is_removed() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event = permission_asked_event(
        "per_fail",
        &session_id,
        "shell",
        &["touch file"],
        &["touch *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("asked");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = button_data(&keyboard, PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let message_id = permission_pending(&rig, &key).message_id.expect("msg");
    rig.opencode.fail_permission_reply(500);

    let callback = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("failed permission reply");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_FAILED_REPLY)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(permission_pending(&rig, &key).consumed_at.is_some());

    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("double click after failure");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn permission_replied_once_event_clears_matching_action_without_backend_call() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event_a = permission_asked_event("per_reply_a", &session_id, "shell", &["ls"], &["ls *"]);
    let event_b = permission_asked_event("per_reply_b", &session_id, "shell", &["pwd"], &["pwd"]);
    rig.dialogue
        .handle_server_event(&event_a)
        .await
        .expect("asked a");
    rig.dialogue
        .handle_server_event(&event_b)
        .await
        .expect("asked b");
    let keyboards = rig.telegram.keyboard_messages();
    let key_a = button_data(&keyboards[0]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let key_b = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let message_a = permission_pending(&rig, &key_a).message_id.expect("msg a");

    let replied = permission_replied_event(&session_id, "per_reply_a", "once");
    rig.dialogue
        .handle_server_event(&replied)
        .await
        .expect("permission.replied once");
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert!(permission_pending(&rig, &key_a).consumed_at.is_some());
    assert_eq!(permission_pending(&rig, &key_b).consumed_at, None);
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_a).await;

    let callback_a = accepted_callback(CallbackAction::PermissionOnce, &key_a, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback_a)
        .await
        .expect("stale callback");
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn permission_replied_reject_event_clears_session_siblings() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event_a = permission_asked_event("per_reject_a", &session_id, "shell", &["ls"], &["ls *"]);
    let event_b = permission_asked_event("per_reject_b", &session_id, "shell", &["pwd"], &["pwd"]);
    rig.dialogue
        .handle_server_event(&event_a)
        .await
        .expect("asked a");
    rig.dialogue
        .handle_server_event(&event_b)
        .await
        .expect("asked b");
    let keyboards = rig.telegram.keyboard_messages();
    let key_a = button_data(&keyboards[0]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let key_b = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let message_a = permission_pending(&rig, &key_a).message_id.expect("msg a");
    let message_b = permission_pending(&rig, &key_b).message_id.expect("msg b");

    let replied = permission_replied_event(&session_id, "per_reject_a", "reject");
    rig.dialogue
        .handle_server_event(&replied)
        .await
        .expect("permission.replied reject");
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert!(permission_pending(&rig, &key_a).consumed_at.is_some());
    assert!(permission_pending(&rig, &key_b).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_a).await;
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_b).await;

    let callback_b = accepted_callback(CallbackAction::PermissionOnce, &key_b, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback_b)
        .await
        .expect("stale sibling");
    assert!(rig.opencode.permission_reply_requests().is_empty());
}

#[tokio::test]
async fn permission_expiry_auto_denies_once_and_clears_siblings_and_keyboards() {
    let rig = DialogueRig::with_ttl(1).await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event_a = permission_asked_event("per_exp_a", &session_id, "shell", &["ls"], &["ls *"]);
    let event_b = permission_asked_event("per_exp_b", &session_id, "shell", &["pwd"], &["pwd"]);
    rig.dialogue
        .handle_server_event(&event_a)
        .await
        .expect("asked a");
    rig.dialogue
        .handle_server_event(&event_b)
        .await
        .expect("asked b");
    let keyboards = rig.telegram.keyboard_messages();
    let key_a = button_data(&keyboards[0]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let key_b = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let message_a = permission_pending(&rig, &key_a).message_id.expect("msg a");
    let message_b = permission_pending(&rig, &key_b).message_id.expect("msg b");

    wait_for(Duration::from_secs(4), || {
        rig.opencode.permission_reply_requests().len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1, "expiry must reject exactly once");
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert!(permission_pending(&rig, &key_a).consumed_at.is_some());
    assert!(permission_pending(&rig, &key_b).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_a).await;
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_b).await;
    assert!(
        rig.telegram
            .sent_texts()
            .iter()
            .any(|text| text == PERMISSION_EXPIRED_NOTICE),
        "expired notice missing: {:?}",
        rig.telegram.sent_texts()
    );

    // Clicking after expiry (or after sibling invalidation) sends no second decision.
    let leftover = button_data(&keyboards[0]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let callback = accepted_callback(CallbackAction::PermissionOnce, &leftover, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("post-expiry callback");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn always_confirmation_expiry_rejects_the_pending_request_once() {
    let rig = DialogueRig::with_ttl(1).await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event = permission_asked_event("per_always_exp", &session_id, "shell", &["ls"], &["ls *"]);
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("asked");
    let initial_keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let initial_key = button_data(&initial_keyboard, PERMISSION_ALWAYS_BUTTON_TEXT)
        .strip_prefix("pa:")
        .expect("pa")
        .to_owned();
    let always = accepted_callback(
        CallbackAction::PermissionAlways,
        &initial_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&always)
        .await
        .expect("always preview");
    let confirm_keyboard = rig.telegram.last_reply_markup().expect("confirm keyboard");
    let confirm_key = button_data(&confirm_keyboard, PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT)
        .strip_prefix("ya:")
        .expect("ya")
        .to_owned();
    let confirm_message = permission_pending(&rig, &confirm_key)
        .message_id
        .expect("confirm message");
    assert!(rig.opencode.permission_reply_requests().is_empty());

    wait_for(Duration::from_secs(4), || {
        rig.opencode.permission_reply_requests().len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_always_exp/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert!(permission_pending(&rig, &confirm_key).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, confirm_message).await;
    assert!(
        rig.telegram
            .sent_texts()
            .iter()
            .any(|text| text == PERMISSION_EXPIRED_NOTICE)
    );

    let confirm = accepted_callback(
        CallbackAction::PermissionAlwaysConfirm,
        &confirm_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("late confirm");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn long_permission_request_is_delivered_as_document_before_buttons() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let long_command = format!("echo START-MARKER {} END-MARKER", "x".repeat(4_000));
    let event = permission_asked_event(
        "per_long",
        &session_id,
        "shell",
        &[long_command.as_str()],
        &["echo *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("long permission asked");

    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].chat_id, CHAT_ID);
    assert!(
        documents[0]
            .filename
            .starts_with(PERMISSION_REQUEST_DOCUMENT_PREFIX)
    );
    assert!(documents[0].filename.ends_with(".txt"));
    assert_eq!(
        documents[0].caption.as_deref(),
        Some(PERMISSION_REQUEST_DOCUMENT_CAPTION)
    );
    let document_text = String::from_utf8(documents[0].bytes.clone()).expect("UTF-8 document");
    assert!(
        document_text.contains(&long_command),
        "full command missing"
    );
    assert!(document_text.contains("START-MARKER"));
    assert!(document_text.contains("END-MARKER"));

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(
        keyboards[0]["text"],
        json!(PERMISSION_REQUEST_DOCUMENT_PROMPT)
    );
    assert_eq!(keyboards[0]["parse_mode"], json!("HTML"));
    let key = button_data(&keyboards[0]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    assert!(permission_pending(&rig, &key).message_id.is_some());

    // Document must be requested before the button message.
    let requests = rig.telegram.requests();
    let document_index = requests
        .iter()
        .position(|request| request.path() == "/bottest-token/sendDocument")
        .expect("document request");
    let keyboard_index = requests
        .iter()
        .position(|request| {
            request.path() == "/bottest-token/sendMessage"
                && request.json().get("reply_markup").is_some()
        })
        .expect("keyboard request");
    assert!(document_index < keyboard_index);

    let callback = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("once after document");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].json(), json!({ "decision": "once" }));
}

#[tokio::test]
async fn long_permission_request_upload_failure_denies_without_showing_buttons() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.telegram.fail_next_document(500, "upload failed");
    let long_command = format!("echo UNSEEN {}", "y".repeat(4_000));
    let event = permission_asked_event(
        "per_long_fail",
        &session_id,
        "shell",
        &[long_command.as_str()],
        &["echo *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("failed document delivery handled");

    assert!(
        rig.telegram.keyboard_messages().is_empty(),
        "approval buttons must not appear when full content was not delivered"
    );
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_long_fail/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_permission_actions()
            .expect("list")
            .is_empty()
    );
    assert!(
        rig.telegram
            .sent_texts()
            .iter()
            .any(|text| text == PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE)
    );
}

#[tokio::test]
async fn long_always_rule_is_delivered_as_document_before_confirm_buttons() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let long_pattern = format!("echo CONFIRM-MARKER {}", "z".repeat(4_000));
    let event = permission_asked_event(
        "per_long_rule",
        &session_id,
        "shell",
        &["echo test"],
        &[long_pattern.as_str()],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("asked");
    let initial_keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let initial_key = button_data(&initial_keyboard, PERMISSION_ALWAYS_BUTTON_TEXT)
        .strip_prefix("pa:")
        .expect("pa")
        .to_owned();
    let always = accepted_callback(
        CallbackAction::PermissionAlways,
        &initial_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&always)
        .await
        .expect("always preview");
    assert!(rig.opencode.permission_reply_requests().is_empty());

    let documents = rig.telegram.sent_documents();
    assert_eq!(
        documents.len(),
        2,
        "expected the long request document and the long rule document"
    );
    assert!(
        documents[0]
            .filename
            .starts_with(PERMISSION_REQUEST_DOCUMENT_PREFIX)
    );
    assert!(
        documents[1]
            .filename
            .starts_with(PERMISSION_RULE_DOCUMENT_PREFIX)
    );
    assert!(documents[1].filename.ends_with(".txt"));
    assert_eq!(
        documents[1].caption.as_deref(),
        Some(PERMISSION_RULE_DOCUMENT_CAPTION)
    );
    let document_text = String::from_utf8(documents[1].bytes.clone()).expect("UTF-8 document");
    assert!(
        document_text.contains(&long_pattern),
        "full Always rule missing from document"
    );
    assert!(document_text.contains("CONFIRM-MARKER"));

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 2);
    assert_eq!(keyboards[1]["text"], json!(PERMISSION_RULE_DOCUMENT_PROMPT));
    let confirm_key = button_data(
        &keyboards[1]["reply_markup"],
        PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT,
    )
    .strip_prefix("ya:")
    .expect("ya")
    .to_owned();
    let confirm_pending = permission_pending(&rig, &confirm_key);
    assert_eq!(
        confirm_pending.kind,
        PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM
    );
    assert!(confirm_pending.message_id.is_some());

    let requests = rig.telegram.requests();
    let rule_document_index = requests
        .iter()
        .enumerate()
        .filter(|(_, request)| request.path() == "/bottest-token/sendDocument")
        .nth(1)
        .map(|(index, _)| index)
        .expect("rule document request");
    let confirm_keyboard_index = requests
        .iter()
        .enumerate()
        .filter(|(_, request)| {
            request.path() == "/bottest-token/sendMessage"
                && request.json().get("reply_markup").is_some()
        })
        .nth(1)
        .map(|(index, _)| index)
        .expect("confirm keyboard request");
    assert!(rule_document_index < confirm_keyboard_index);

    let confirm = accepted_callback(
        CallbackAction::PermissionAlwaysConfirm,
        &confirm_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm always");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].json(), json!({ "decision": "always" }));
}

#[tokio::test]
async fn long_always_rule_upload_failure_denies_and_clears_siblings() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let long_pattern = format!("echo UNSEEN-RULE {}", "q".repeat(4_000));
    let event_a = permission_asked_event(
        "per_long_rule_fail_a",
        &session_id,
        "shell",
        &["echo test"],
        &[long_pattern.as_str()],
    );
    let event_b = permission_asked_event(
        "per_long_rule_fail_b",
        &session_id,
        "shell",
        &["ls"],
        &["ls *"],
    );
    rig.dialogue
        .handle_server_event(&event_a)
        .await
        .expect("asked a");
    rig.dialogue
        .handle_server_event(&event_b)
        .await
        .expect("asked b");
    let keyboards = rig.telegram.keyboard_messages();
    let key_a = button_data(&keyboards[0]["reply_markup"], PERMISSION_ALWAYS_BUTTON_TEXT)
        .strip_prefix("pa:")
        .expect("pa")
        .to_owned();
    let key_b = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let message_b = permission_pending(&rig, &key_b).message_id.expect("msg b");
    rig.telegram.fail_next_document(500, "upload failed");

    let always = accepted_callback(CallbackAction::PermissionAlways, &key_a, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&always)
        .await
        .expect("failed rule document handled");
    assert_eq!(rig.telegram.keyboard_messages().len(), 2);
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_long_rule_fail_a/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert!(permission_pending(&rig, &key_a).consumed_at.is_some());
    assert!(permission_pending(&rig, &key_b).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_b).await;
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_DOCUMENT_FAILED_REPLY)
    );
    assert!(
        rig.telegram
            .sent_texts()
            .iter()
            .any(|text| text == PERMISSION_RULE_DOCUMENT_FAILED_DENIED_NOTICE)
    );
}

#[tokio::test]
async fn reconcile_expires_persisted_permission_actions_and_clears_siblings() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let key_a = "abababababababababababababababab";
    let key_b = "babababababababababababababababa";
    for (key, request_id, message_id) in [
        (key_a, "per_reconcile_a", 501),
        (key_b, "per_reconcile_b", 502),
    ] {
        lock_store(&rig.store)
            .create_pending_action(&NewPendingAction {
                key: key.to_owned(),
                kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
                chat_id: CHAT_ID,
                from_id: OWNER_ID,
                session_id: Some(session_id.clone()),
                prompt_text: String::new(),
                message_id: Some(message_id),
                permission: Some(PendingPermission {
                    request_id: request_id.to_owned(),
                    action: "shell".to_owned(),
                    resources: vec!["printf 'reconcile'\n".to_owned()],
                    save: vec!["printf *".to_owned()],
                }),
                created_at: 1,
                expires_at: 2,
            })
            .expect("persisted permission action");
    }

    rig.dialogue.reconcile().await.expect("reconcile");

    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_reconcile_a/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert!(permission_pending(&rig, key_a).consumed_at.is_some());
    assert!(permission_pending(&rig, key_b).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, 501).await;
    assert_edit_removed_keyboard(&rig, CHAT_ID, 502).await;
    assert!(
        rig.telegram
            .sent_texts()
            .iter()
            .any(|text| text == PERMISSION_EXPIRED_NOTICE)
    );
    assert_eq!(rig.active_runs().len(), 1, "active run remains active");

    let stale = accepted_callback(CallbackAction::PermissionOnce, key_a, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&stale)
        .await
        .expect("stale callback after reconcile");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn permission_replied_event_invalidates_open_always_confirmation_without_backend_call() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let event = permission_asked_event(
        "per_replied_always",
        &session_id,
        "shell",
        &["ls"],
        &["ls *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("asked");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let initial_key = button_data(&keyboard, PERMISSION_ALWAYS_BUTTON_TEXT)
        .strip_prefix("pa:")
        .expect("pa")
        .to_owned();
    let always = accepted_callback(
        CallbackAction::PermissionAlways,
        &initial_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&always)
        .await
        .expect("always preview");
    let confirm_keyboard = rig.telegram.last_reply_markup().expect("confirm keyboard");
    let confirm_key = button_data(&confirm_keyboard, PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT)
        .strip_prefix("ya:")
        .expect("ya")
        .to_owned();
    let confirm_message = permission_pending(&rig, &confirm_key)
        .message_id
        .expect("confirm message id");
    assert!(rig.opencode.permission_reply_requests().is_empty());

    let replied = permission_replied_event(&session_id, "per_replied_always", "always");
    rig.dialogue
        .handle_server_event(&replied)
        .await
        .expect("permission.replied always");
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert!(permission_pending(&rig, &confirm_key).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, confirm_message).await;

    let confirm = accepted_callback(
        CallbackAction::PermissionAlwaysConfirm,
        &confirm_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("stale confirm");
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}
