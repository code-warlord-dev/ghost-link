//! Dialogue, run finalization, reconciliation, and message-splitting tests.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ghost_link_core::{
    AcceptedUpdate, Admission, ChatKind, MessageUpdate, Redacted, RunStatus, admit_update,
};
use ghost_link_opencode::{OpencodeClient, ServerEvent};
use ghost_link_store::{RunRecord, Store};
use ghost_link_tg::Url;
use serde_json::{Value, json};

use crate::dialogue::{
    BUSY_SESSION_REPLY, Dialogue, HELP_REPLY, NEW_BLOCKED_ACTIVE_RUN_REPLY,
    NEW_SESSION_FAILED_REPLY, NEW_SESSION_REPLY, ONLY_TEXT_SUPPORTED_REPLY, PROMPT_FAILED_REPLY,
    PROMPT_SESSION_FAILED_REPLY, RUN_ABORTED_NOTICE, RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE,
    RUN_FAILED_NOTICE, RUN_NO_ANSWER_NOTICE, RunOutcome, START_REPLY, classify_turn, lock_store,
    split_message,
};
use crate::test_support::{MockOpencode, MockTelegram, success_messages_for_prompt};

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
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let dialogue = Arc::new(Dialogue::new(
            Arc::new(telegram.client()),
            Arc::new(opencode.client()),
            Arc::clone(&store),
            PathBuf::from(PROJECT_DIR),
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
    for command in ["/start", "/help", "/new", "/status"] {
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
async fn busy_session_replies_without_second_run_or_prompt() {
    let rig = DialogueRig::new().await;
    rig.handle(30, Some("first")).await;
    let session_id = rig.session().expect("session");
    let active_before = rig.active_run(&session_id).expect("active run");

    rig.handle(31, Some("second")).await;

    assert_eq!(
        rig.telegram.sent_texts(),
        vec![BUSY_SESSION_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let active_after = rig.active_runs();
    assert_eq!(active_after.len(), 1);
    assert_eq!(active_after[0], active_before);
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
            chunk.chars().count() <= 4096,
            "chunk exceeds Telegram limit: {} chars",
            chunk.chars().count()
        );
    }
    assert_eq!(texts.concat(), answer);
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
