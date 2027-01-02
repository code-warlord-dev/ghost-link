//! Dialogue, run finalization, reconciliation, and message-splitting tests.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ghost_link_core::{
    AcceptedCallback, AcceptedUpdate, Admission, CallbackAction, CallbackAdmission,
    CallbackQueryUpdate, ChatKind, ImageAttachment, ImageMime, MAX_IMAGE_ATTACHMENT_BYTES,
    MAX_PDF_ATTACHMENT_BYTES, MAX_VOICE_ATTACHMENT_BYTES, MediaAttachment, MessageAttachment,
    MessageUpdate, PDF_MIME, PdfAttachment, Redacted, RunStatus, VOICE_MIME, VoiceAttachment,
    admit_callback, admit_update,
};
use ghost_link_opencode::{OpencodeClient, ServerEvent};
use ghost_link_store::{
    ChatMode, FormStatus, NewPendingAction, NewPendingForm, NewQueuedPrompt,
    PENDING_ACTION_KIND_BUSY_CHOICE, PENDING_ACTION_KIND_FORM_CHOICE,
    PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM, PENDING_ACTION_KIND_PERMISSION_CHOICE,
    PENDING_ACTION_KIND_STALE_MESSAGE, PendingAction, PendingForm, PendingFormField,
    PendingFormOption, PendingPermission, RunRecord, Store, StoreError,
};
use ghost_link_tg::Url;
use serde_json::{Value, json};

use crate::dialogue::{
    ALBUM_PROMPT_FALLBACK_TEXT, ALBUM_TOO_LARGE_REPLY, ALBUM_TOO_MANY_IMAGES_REPLY,
    BRIDGE_NO_SESSION_REPLY, BUSY_SESSION_REPLY, CALLBACK_FORM_ALREADY_SETTLED_REPLY,
    CALLBACK_FORM_CANCEL_FAILED_REPLY, CALLBACK_FORM_CANCELLED_REPLY,
    CALLBACK_FORM_NEXT_FIELD_FAILED_REPLY, CALLBACK_FORM_OPTION_RECORDED_REPLY,
    CALLBACK_FORM_SUBMIT_FAILED_REPLY, CALLBACK_FORM_SUBMITTED_REPLY, CALLBACK_INTERRUPTING_REPLY,
    CALLBACK_PERMISSION_ALWAYS_ALLOWED_REPLY, CALLBACK_PERMISSION_ALWAYS_CONFIRM_REPLY,
    CALLBACK_PERMISSION_DENIED_REPLY, CALLBACK_PERMISSION_DOCUMENT_FAILED_REPLY,
    CALLBACK_PERMISSION_FAILED_REPLY, CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY,
    CALLBACK_QUEUED_REPLY, CALLBACK_STALE_CONFIRMED_REPLY, CALLBACK_STALE_DISCARDED_REPLY,
    CALLBACK_UNAVAILABLE_REPLY, CANCEL_NO_ACTIVE_REPLY, CANCEL_REQUESTED_REPLY, Dialogue,
    FINAL_ANSWER_DELIVERY_FAILED_NOTICE, FORM_ALREADY_SETTLED_NOTICE, FORM_ANSWER_SUBMITTED_NOTICE,
    FORM_CANCEL_BUTTON_TEXT, FORM_CANCEL_FAILED_NOTICE, FORM_CANCEL_MESSAGE, FORM_CANCELLED_NOTICE,
    FORM_DELIVERY_FAILED_CANCEL_MESSAGE, FORM_EXPIRED_CANCEL_MESSAGE, FORM_EXPIRED_NOTICE,
    FORM_NEXT_FIELD_FAILED_CANCELLED_NOTICE, FORM_OPTION_ONLY_REMINDER,
    FORM_REQUEST_CONTROLS_FAILED_CANCELLED_NOTICE, FORM_REQUEST_DOCUMENT_CAPTION,
    FORM_REQUEST_DOCUMENT_FAILED_CANCELLED_NOTICE, FORM_REQUEST_DOCUMENT_PREFIX,
    FORM_SUBMIT_FAILED_NOTICE, FORM_SUBMITTING_RECONCILE_NOTICE, FORMATTED_PARSE_MODE, HELP_REPLY,
    IMAGE_DOWNLOAD_FAILED_REPLY, IMAGE_INVALID_REPLY, IMAGE_PROMPT_FALLBACK_TEXT,
    IMAGE_TOO_LARGE_REPLY, INTERRUPT_BUTTON_TEXT, MODE_INVALID_ARGUMENT_REPLY, MODE_USAGE_REPLY,
    MODEL_BLOCKED_ACTIVE_RUN_REPLY, MODEL_INVALID_ARGUMENT_REPLY, MODEL_LIST_LIMIT,
    MODEL_NAME_MAX_CHARS, MODEL_NO_SESSION_REPLY, MODEL_SELECTED_PREFIX,
    MODEL_SESSION_FAILED_REPLY, MODEL_SESSION_NOT_FOUND_REPLY, MODEL_SET_FAILED_REPLY,
    MODEL_UNKNOWN_REPLY, MODEL_USAGE_REPLY, MODEL_VARIANT_LIST_LIMIT, MODEL_WRONG_PROJECT_REPLY,
    MODELS_ERROR_REPLY, MODELS_HEADER_PREFIX, MirrorState, NEW_BLOCKED_ACTIVE_RUN_REPLY,
    NEW_SESSION_FAILED_REPLY, NEW_SESSION_REPLY, NO_MODELS_PREFIX, NO_PROJECTS_REPLY,
    NO_SESSIONS_PREFIX, ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY, ONLY_TEXT_SUPPORTED_REPLY,
    PDF_DOWNLOAD_FAILED_REPLY, PDF_EXTRACTION_FAILED_REPLY, PDF_INVALID_REPLY,
    PDF_PROMPT_FALLBACK_TEXT, PDF_TEXT_BEGIN_DELIMITER, PDF_TEXT_END_DELIMITER,
    PDF_TOO_LARGE_REPLY, PERMISSION_ALWAYS_BUTTON_TEXT, PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT,
    PERMISSION_CONFIRM_DENY_BUTTON_TEXT, PERMISSION_DENY_BUTTON_TEXT, PERMISSION_EXPIRED_NOTICE,
    PERMISSION_ONCE_BUTTON_TEXT, PERMISSION_REQUEST_DELIVERY_FAILED_DENIED_NOTICE,
    PERMISSION_REQUEST_DOCUMENT_CAPTION, PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE,
    PERMISSION_REQUEST_DOCUMENT_PREFIX, PERMISSION_REQUEST_DOCUMENT_PROMPT,
    PERMISSION_RULE_DOCUMENT_CAPTION, PERMISSION_RULE_DOCUMENT_FAILED_DENIED_NOTICE,
    PERMISSION_RULE_DOCUMENT_PREFIX, PERMISSION_RULE_DOCUMENT_PROMPT,
    PROJECT_ALREADY_SELECTED_PREFIX, PROJECT_BLOCKED_ACTIVE_RUN_REPLY,
    PROJECT_INVALID_ARGUMENT_REPLY, PROJECT_SELECTED_PREFIX, PROJECT_UNKNOWN_REPLY,
    PROJECT_USAGE_REPLY, PROJECTS_HEADER, PROMPT_FAILED_REPLY, PROMPT_SESSION_FAILED_REPLY,
    QUEUE_BUTTON_TEXT, RESPONSE_DOCUMENT_CAPTION, RESPONSE_DOCUMENT_FILENAME,
    RESUME_ACTIVE_CHECK_FAILED_REPLY, RESUME_BLOCKED_ACTIVE_RUN_REPLY,
    RESUME_INVALID_ARGUMENT_REPLY, RESUME_SESSION_ACTIVE_REPLY, RESUME_SESSION_FAILED_REPLY,
    RESUME_SESSION_NOT_FOUND_REPLY, RESUME_USAGE_REPLY, RESUME_WRONG_PROJECT_REPLY,
    RESUMED_SESSION_PREFIX, RUN_ABORTED_NOTICE, RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE,
    RUN_FAILED_NOTICE, RUN_NO_ANSWER_NOTICE, RunOutcome, SESSIONS_ERROR_REPLY,
    SESSIONS_HEADER_PREFIX, STALE_IMAGE_PLACEHOLDER,
    STALE_MESSAGE_DELIVERY_FAILED_DISCARDED_NOTICE, STALE_MESSAGE_DISCARD_BUTTON_TEXT,
    STALE_MESSAGE_DOCUMENT_CAPTION, STALE_MESSAGE_DOCUMENT_FAILED_DISCARDED_NOTICE,
    STALE_MESSAGE_DOCUMENT_PREFIX, STALE_MESSAGE_DOCUMENT_PROMPT, STALE_MESSAGE_EXPIRED_NOTICE,
    STALE_MESSAGE_SEND_BUTTON_TEXT, STALE_PDF_METADATA_PREFIX, STALE_PDF_PLACEHOLDER,
    STALE_VOICE_METADATA_PREFIX, STALE_VOICE_PLACEHOLDER, START_REPLY, STOP_FAILED_NOTICE,
    TELEGRAM_ORIGIN_MARKER, UNEXPECTED_ARGUMENTS_REPLY, UNKNOWN_COMMAND_REPLY,
    VARIANT_INVALID_ARGUMENT_REPLY, VARIANT_MODEL_UNAVAILABLE_REPLY, VARIANT_NO_MODEL_REPLY,
    VARIANT_NONE_AVAILABLE_REPLY, VARIANT_SELECTED_PREFIX, VARIANT_SET_FAILED_REPLY,
    VARIANT_UNKNOWN_PREFIX, VARIANT_UNKNOWN_SUFFIX, VARIANT_USAGE_REPLY,
    VOICE_DOWNLOAD_FAILED_REPLY, VOICE_INVALID_REPLY, VOICE_NOT_AVAILABLE_REPLY,
    VOICE_NOT_ENABLED_REPLY, VOICE_TOO_LARGE_REPLY, VOICE_TRANSCRIPTION_FAILED_REPLY,
    classify_turn, lock_store, split_message,
};
use crate::dialogue::{
    ALIAS_ALREADY_SET_PREFIX, ALIAS_CONFLICT_REPLY, ALIAS_INVALID_ARGUMENT_REPLY, ALIAS_LIST_LIMIT,
    ALIAS_NO_SESSION_REPLY, ALIAS_NOT_FOUND_PREFIX, ALIAS_OTHER_PROJECT_REPLY,
    ALIAS_REMOVED_PREFIX, ALIAS_SESSION_ARCHIVED_REPLY, ALIAS_SESSION_FAILED_REPLY,
    ALIAS_SESSION_NOT_FOUND_REPLY, ALIAS_SET_PREFIX, ALIAS_STORE_FAILED_REPLY,
    ALIAS_UPDATED_PREFIX, ALIAS_USAGE_REPLY, ALIAS_WRONG_PROJECT_REPLY, ALIASES_EMPTY_REPLY,
    ALIASES_ERROR_REPLY, ALIASES_HEADER, RESUME_SESSION_ARCHIVED_REPLY, SHORT_SESSION_ID_CHARS,
    SWITCH_MARKER_NONE_LABEL, SWITCH_MARKER_PREFIX, SWITCH_MARKER_SUFFIX,
    UNALIAS_INVALID_ARGUMENT_REPLY, UNALIAS_STORE_FAILED_REPLY, UNALIAS_USAGE_REPLY,
    alias_save_store_reply, aliases_list_store_reply, short_session_id, switch_marker_text,
    unalias_store_reply,
};
use crate::format::{DOCUMENT_THRESHOLD_UTF16_UNITS, TELEGRAM_SAFE_MESSAGE_UTF16_UNITS, utf16_len};
use crate::pdf::{FakePdfExtractor, PdfExtractError, PdfExtractor};
use crate::test_support::{
    LogCapture, MockOpencode, MockTelegram, TEST_OPENCODE_PASSWORD, TEST_TELEGRAM_TOKEN, TestClock,
    drain_outbox, drain_outbox_at, success_messages_for_prompt, unix_now_secs, wait_for,
};

const OWNER_ID: u64 = 123_456_789;
const CHAT_ID: i64 = 123_456_789;
const OTHER_CHAT_ID: i64 = 987_654_321;
const MESSAGE_DATE: i64 = 1_767_000_000;
const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";
const PROJECT_NAME: &str = "ghostlink";
const SECOND_PROJECT_DIR: &str = "/tmp/ghostlink-test-project-two";
const SECOND_PROJECT_NAME: &str = "second";
const FINAL_ANSWER: &str = "MOCK_TEXT: hello from mock";
/// Short TTL for real-time expiry tests: long enough for deterministic setup
/// (including the whole-second clock granularity), short enough to keep tests fast.
const SHORT_TTL_TEST_SECS: u64 = 3;
/// Generous wall-clock timeout for the background expiry task to fire.
const EXPIRY_WAIT_TIMEOUT: Duration = Duration::from_secs(8);

struct DialogueRig {
    telegram: MockTelegram,
    opencode: MockOpencode,
    store: Arc<Mutex<Store>>,
    dialogue: Arc<Dialogue>,
    mirror_control: crate::mirror::MirrorControl,
}

fn default_projects() -> BTreeMap<String, PathBuf> {
    BTreeMap::from([(PROJECT_NAME.to_owned(), PathBuf::from(PROJECT_DIR))])
}

fn status_text(
    backend: &str,
    project: &str,
    session: &str,
    model: &str,
    run: &str,
    confirmations: usize,
    forms: usize,
) -> String {
    status_text_for_mode(
        "pult",
        "disabled",
        backend,
        project,
        session,
        model,
        run,
        confirmations,
        forms,
    )
}

#[allow(clippy::too_many_arguments)]
fn status_text_for_mode(
    mode: &str,
    mirror: &str,
    backend: &str,
    project: &str,
    session: &str,
    model: &str,
    run: &str,
    confirmations: usize,
    forms: usize,
) -> String {
    format!(
        "GhostLink is running.\n{backend}\nMode: {mode}\nProject: {project}\nSession: {session}\nModel: {model}\nActive run: {run}\nPending confirmations: {confirmations}\nPending forms: {forms}\nMirror: {mirror}"
    )
}

fn help_text(mode: &str, project: &str, session: &str, mirror: &str) -> String {
    format!("{HELP_REPLY}\nMode: {mode}\nProject: {project}\nSession: {session}\nMirror: {mirror}")
}

fn two_projects() -> BTreeMap<String, PathBuf> {
    BTreeMap::from([
        (PROJECT_NAME.to_owned(), PathBuf::from(PROJECT_DIR)),
        (
            SECOND_PROJECT_NAME.to_owned(),
            PathBuf::from(SECOND_PROJECT_DIR),
        ),
    ])
}

impl DialogueRig {
    async fn new() -> Self {
        Self::with_ttl(300).await
    }

    async fn with_ttl(ttl_secs: u64) -> Self {
        Self::with_projects(default_projects(), ttl_secs).await
    }

    async fn with_projects(projects: BTreeMap<String, PathBuf>, ttl_secs: u64) -> Self {
        Self::with_projects_and_throttle(projects, ttl_secs, Duration::from_millis(5)).await
    }

    async fn with_projects_and_throttle(
        projects: BTreeMap<String, PathBuf>,
        ttl_secs: u64,
        draft_throttle: Duration,
    ) -> Self {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let mirror_control = crate::mirror::MirrorControl::new();
        let dialogue = Arc::new(
            Dialogue::new(
                Arc::new(telegram.client()),
                Arc::new(opencode.client()),
                Arc::clone(&store),
                projects,
                ttl_secs,
            )
            .with_pdf_extractor(Arc::new(FakePdfExtractor::success("Extracted PDF text.")))
            .with_streaming_throttle(draft_throttle)
            .with_mirror_control(mirror_control.clone()),
        );
        Self {
            telegram,
            opencode,
            store,
            dialogue,
            mirror_control,
        }
    }

    async fn with_pdf_extractor_and_stale_clock(
        pdf_extractor: Arc<dyn PdfExtractor>,
        ttl_secs: u64,
        stale_secs: u64,
        clock: TestClock,
    ) -> Self {
        Self::with_pdf_extractor_stale_clock_projects(
            pdf_extractor,
            default_projects(),
            ttl_secs,
            stale_secs,
            clock,
            Duration::from_millis(5),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn with_pdf_extractor_stale_clock_projects(
        pdf_extractor: Arc<dyn PdfExtractor>,
        projects: BTreeMap<String, PathBuf>,
        ttl_secs: u64,
        stale_secs: u64,
        clock: TestClock,
        draft_throttle: Duration,
    ) -> Self {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let mirror_control = crate::mirror::MirrorControl::new();
        let dialogue = Arc::new(
            Dialogue::new(
                Arc::new(telegram.client()),
                Arc::new(opencode.client()),
                Arc::clone(&store),
                projects,
                ttl_secs,
            )
            .with_pdf_extractor(pdf_extractor)
            .with_stale_message_secs(stale_secs)
            .with_clock(clock.reader())
            .with_streaming_throttle(draft_throttle)
            .with_mirror_control(mirror_control.clone()),
        );
        Self {
            telegram,
            opencode,
            store,
            dialogue,
            mirror_control,
        }
    }

    async fn with_pdf_extractor(pdf_extractor: Arc<dyn PdfExtractor>) -> Self {
        Self::with_pdf_extractor_and_stale_clock(
            pdf_extractor,
            300,
            300,
            TestClock::new(unix_now_secs()),
        )
        .await
    }

    async fn with_voice_model(model: Option<&str>) -> Self {
        Self::with_voice_model_and_clock(model, 300, 300, TestClock::new(unix_now_secs())).await
    }

    async fn with_voice_model_and_clock(
        model: Option<&str>,
        ttl_secs: u64,
        stale_secs: u64,
        clock: TestClock,
    ) -> Self {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let mirror_control = crate::mirror::MirrorControl::new();
        let dialogue = Arc::new(
            Dialogue::new(
                Arc::new(telegram.client()),
                Arc::new(opencode.client()),
                Arc::clone(&store),
                default_projects(),
                ttl_secs,
            )
            .with_voice_transcription_model(model)
            .with_stale_message_secs(stale_secs)
            .with_clock(clock.reader())
            .with_pdf_extractor(Arc::new(FakePdfExtractor::success("Extracted PDF text.")))
            .with_streaming_throttle(Duration::from_millis(5))
            .with_mirror_control(mirror_control.clone()),
        );
        Self {
            telegram,
            opencode,
            store,
            dialogue,
            mirror_control,
        }
    }

    async fn with_stale_clock(ttl_secs: u64, stale_secs: u64, clock: TestClock) -> Self {
        Self::with_stale_clock_projects(
            default_projects(),
            ttl_secs,
            stale_secs,
            clock,
            Duration::from_millis(5),
        )
        .await
    }

    async fn with_stale_clock_projects(
        projects: BTreeMap<String, PathBuf>,
        ttl_secs: u64,
        stale_secs: u64,
        clock: TestClock,
        draft_throttle: Duration,
    ) -> Self {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let mirror_control = crate::mirror::MirrorControl::new();
        let dialogue = Arc::new(
            Dialogue::new(
                Arc::new(telegram.client()),
                Arc::new(opencode.client()),
                Arc::clone(&store),
                projects,
                ttl_secs,
            )
            .with_stale_message_secs(stale_secs)
            .with_clock(clock.reader())
            .with_pdf_extractor(Arc::new(FakePdfExtractor::success("Extracted PDF text.")))
            .with_streaming_throttle(draft_throttle)
            .with_mirror_control(mirror_control.clone()),
        );
        Self {
            telegram,
            opencode,
            store,
            dialogue,
            mirror_control,
        }
    }

    fn accepted(update_id: i64, text: Option<&str>) -> AcceptedUpdate {
        accepted_update(update_id, OWNER_ID, CHAT_ID, text)
    }

    async fn drain_outbox(&self) {
        drain_outbox(&self.dialogue).await;
    }

    async fn handle(&self, update_id: i64, text: Option<&str>) {
        self.dialogue
            .handle_update(&Self::accepted(update_id, text))
            .await
            .expect("handle update");
        self.drain_outbox().await;
    }

    fn session(&self) -> Option<String> {
        lock_store(&self.store)
            .get_session(CHAT_ID)
            .expect("get session")
    }

    fn set_mode(&self, mode: ChatMode) {
        lock_store(&self.store)
            .set_mode(CHAT_ID, mode)
            .expect("set chat mode");
    }

    fn bind_session(&self, session_id: &str) {
        lock_store(&self.store)
            .set_session(CHAT_ID, session_id)
            .expect("bind session");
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
        self.drain_outbox().await;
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
    accepted_update_dated(update_id, from_id, chat_id, text, unix_now_secs())
}

fn accepted_update_dated(
    update_id: i64,
    from_id: u64,
    chat_id: i64,
    text: Option<&str>,
    message_date: i64,
) -> AcceptedUpdate {
    let update = MessageUpdate {
        attachment: None,
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(from_id),
        chat_id,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date,
    };
    match admit_update(&update, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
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
    assert_eq!(
        body["text"],
        json!(format!("{text}\n{TELEGRAM_ORIGIN_MARKER}"))
    );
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
        rig.telegram.sent_non_marker_texts(),
        vec![
            START_REPLY.to_owned(),
            help_text("pult", PROJECT_NAME, "none", "disabled")
        ]
    );
    for command in [
        "/start",
        "/help",
        "/mode",
        "/projects",
        "/project",
        "/new",
        "/sessions",
        "/resume",
        "/alias",
        "/aliases",
        "/unalias",
        "/models",
        "/model",
        "/variant",
        "/status",
        "/cancel",
        "/stop",
    ] {
        assert!(HELP_REPLY.contains(command), "{HELP_REPLY}");
    }
    assert!(HELP_REPLY.contains("prompt"));
    assert!(HELP_REPLY.contains("/mode [pult|bridge]"));
    assert!(HELP_REPLY.contains("durable outbox"));
    assert!(HELP_REPLY.contains("Every Telegram-originated prompt in both pult and bridge modes"));
    assert!(HELP_REPLY.contains("└─ Отправлено из Telegram"));
    assert!(HELP_REPLY.contains("└─ Отправлено с <label>.OpenCode.TUI"));
    assert!(HELP_REPLY.contains("└─ Ответ из <label>.OpenCode.TUI"));
    assert!(HELP_REPLY.contains("finalized TUI-originated assistant text"));
    assert!(HELP_REPLY.contains("/model <provider/model[#variant]>"));
    assert!(HELP_REPLY.contains("/variant <name>"));
    assert!(HELP_REPLY.contains("/resume <alias|session-id>"));
    assert!(HELP_REPLY.contains("/alias <name>"));
    assert!(HELP_REPLY.contains("/alias <name> <session-id>"));
    assert!(HELP_REPLY.contains("/aliases"));
    assert!(HELP_REPLY.contains("/unalias <name>"));
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[test]
fn mirror_state_reports_disabled_active_and_paused_lines() {
    assert_eq!(MirrorState::Disabled.status_line(), "Mirror: disabled");
    assert_eq!(MirrorState::Active.status_line(), "Mirror: active");
    assert_eq!(
        MirrorState::Paused.status_line(),
        "Mirror: paused: session unavailable"
    );

    let control = crate::mirror::MirrorControl::new();
    assert_eq!(
        control
            .state_for(CHAT_ID, ChatMode::Pult, None)
            .status_line(),
        "Mirror: disabled"
    );
    assert_eq!(
        control
            .state_for(CHAT_ID, ChatMode::Pult, Some("ses_test_1"))
            .status_line(),
        "Mirror: active"
    );
    assert_eq!(
        control
            .state_for(CHAT_ID, ChatMode::Bridge, None)
            .status_line(),
        "Mirror: disabled"
    );
    assert_eq!(
        control
            .state_for(CHAT_ID, ChatMode::Bridge, Some("ses_test_1"))
            .status_line(),
        "Mirror: active"
    );
    assert!(control.mark_paused(CHAT_ID, "ses_test_1"));
    assert_eq!(
        control
            .state_for(CHAT_ID, ChatMode::Bridge, Some("ses_test_1"))
            .status_line(),
        "Mirror: paused: session unavailable"
    );
    assert_eq!(
        control
            .state_for(CHAT_ID, ChatMode::Pult, Some("ses_test_1"))
            .status_line(),
        "Mirror: paused: session unavailable"
    );
    control.request_recheck(CHAT_ID);
    assert_eq!(
        control
            .state_for(CHAT_ID, ChatMode::Bridge, Some("ses_test_1"))
            .status_line(),
        "Mirror: active"
    );
}

#[tokio::test]
async fn new_creates_session_with_client_id_project_and_stores_mapping() {
    let rig = DialogueRig::new().await;
    rig.handle(10, Some("/new")).await;

    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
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
    let sent = rig.telegram.sent_non_marker_texts();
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
        rig.telegram.sent_non_marker_texts(),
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
        rig.telegram.sent_non_marker_texts(),
        vec![NEW_SESSION_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.session(), None);
    assert!(rig.active_runs().is_empty());

    rig.opencode.allow_session_create();
    rig.handle(14, Some("/new")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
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

    assert!(rig.telegram.sent_non_marker_texts().is_empty());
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
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("second prompt\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
    assert_eq!(rig.telegram.sent_non_marker_texts().len(), 0);
}

#[tokio::test]
async fn plain_text_creation_failure_replies_honestly_without_run() {
    let rig = DialogueRig::new().await;
    rig.opencode.fail_session_create(503);
    rig.handle(22, Some("hello")).await;

    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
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
        rig.telegram.sent_non_marker_texts(),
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
        rig.telegram.sent_non_marker_texts(),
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
        attachments: Vec::new(),
        key: key.to_owned(),
        kind: PENDING_ACTION_KIND_BUSY_CHOICE.to_owned(),
        chat_id,
        from_id,
        session_id: Some(session_id.to_owned()),
        prompt_text: prompt_text.to_owned(),
        message_id: None,
        permission: None,
        form_id: None,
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
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("queued prompt\n{TELEGRAM_ORIGIN_MARKER}"))
    );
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
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("urgent second\n{TELEGRAM_ORIGIN_MARKER}"))
    );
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
        json!(format!("queued after failure\n{TELEGRAM_ORIGIN_MARKER}"))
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
        rig.telegram.sent_non_marker_texts(),
        vec![CANCEL_NO_ACTIVE_REPLY.to_owned()]
    );
    assert!(rig.opencode.requests().is_empty());

    rig.handle(38, Some("/new")).await;
    rig.handle(39, Some("/stop")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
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
            attachments: Vec::new(),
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
        rig.telegram.sent_non_marker_texts(),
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
    assert_eq!(rig.telegram.sent_non_marker_texts().len(), 2);
    assert_eq!(rig.telegram.sent_non_marker_texts()[1], RUN_ABORTED_NOTICE);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    // `/stop` alias follows the same active-run path.
    rig.handle(42, Some("second")).await;
    rig.handle(43, Some("/stop")).await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 2);
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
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
            attachments: Vec::new(),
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
        rig.telegram.sent_non_marker_texts(),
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
            attachments: Vec::new(),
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
        rig.telegram.sent_non_marker_texts(),
        vec!["MOCK_TEXT: hello from mock".to_owned()]
    );
    assert_eq!(rig.run(1).status, RunStatus::Done);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1].json()["id"], json!("msg_queued_once"));
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("queued once\n{TELEGRAM_ORIGIN_MARKER}"))
    );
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
                attachments: Vec::new(),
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
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("queued one\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(prompts[1].json()["id"], json!("msg_queued_0"));
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        1
    );
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned(), PROMPT_FAILED_REPLY.to_owned()]
    );
}

#[tokio::test]
async fn prompt_failure_marks_run_failed_and_replies_without_retry() {
    let rig = DialogueRig::new().await;
    rig.opencode.fail_prompt(500);
    rig.handle(40, Some("please run")).await;

    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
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
        rig.telegram.sent_non_marker_texts(),
        vec![status_text(
            "OpenCode: connected (version 2.7.0)",
            PROJECT_NAME,
            "none",
            "none",
            "none",
            0,
            0
        )]
    );
    assert!(rig.opencode.session_create_requests().is_empty());

    rig.handle(51, Some("work")).await;
    let session_id = rig.session().expect("session created");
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

    let backend = "OpenCode: connected (version 2.7.0)";
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![
            status_text(backend, PROJECT_NAME, "none", "none", "none", 0, 0),
            status_text_for_mode(
                "pult",
                "active",
                backend,
                PROJECT_NAME,
                &session_id,
                "none",
                "running",
                0,
                0
            ),
            status_text_for_mode(
                "pult",
                "active",
                backend,
                PROJECT_NAME,
                &session_id,
                "none",
                "awaiting input",
                0,
                0
            ),
            status_text_for_mode(
                "pult",
                "active",
                backend,
                PROJECT_NAME,
                &session_id,
                "none",
                "none",
                0,
                0
            ),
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
        rig.telegram.sent_non_marker_texts(),
        vec![status_text(
            "OpenCode: unavailable",
            PROJECT_NAME,
            "none",
            "none",
            "none",
            0,
            0
        )]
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
        default_projects(),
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
        telegram.sent_non_marker_texts(),
        vec![status_text_for_mode(
            "pult",
            "active",
            "OpenCode: unavailable",
            PROJECT_NAME,
            "ses_offline",
            "unavailable",
            "running",
            0,
            0
        )]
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

    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    let sent = rig.telegram.sent_non_marker_messages();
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
        rig.telegram.sent_non_marker_texts(),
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

    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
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
        failed_rig.telegram.sent_non_marker_texts(),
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
    assert_eq!(failed_rig.telegram.sent_non_marker_texts().len(), 1);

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
        aborted_rig.telegram.sent_non_marker_texts(),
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
    assert_eq!(aborted_rig.telegram.sent_non_marker_texts().len(), 1);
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
        rig.telegram.sent_non_marker_texts(),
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
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    assert_eq!(rig.messages_requests("ses_existing"), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Done);

    rig.dialogue.reconcile().await.expect("second reconcile");
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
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

    assert!(rig.telegram.sent_non_marker_texts().is_empty());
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
        rig.telegram.sent_non_marker_texts(),
        vec![RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE.to_owned()]
    );
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);

    rig.dialogue.reconcile().await.expect("second reconcile");
    assert_eq!(rig.telegram.sent_non_marker_texts().len(), 1);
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
    let sent = rig.telegram.sent_non_marker_messages();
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

    assert!(rig.telegram.sent_non_marker_texts().is_empty());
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

    assert!(rig.telegram.sent_non_marker_texts().is_empty());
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

    let texts = rig.telegram.sent_non_marker_texts();
    assert!(texts.len() >= 2, "long answer must be chunked");
    for chunk in &texts {
        assert!(
            utf16_len(chunk) <= TELEGRAM_SAFE_MESSAGE_UTF16_UNITS,
            "chunk exceeds safe Telegram budget: {} units",
            utf16_len(chunk)
        );
    }
    let sent = rig.telegram.sent_non_marker_messages();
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
async fn final_delivery_transient_failure_retries_from_outbox_without_prompt_replay() {
    let rig = DialogueRig::new().await;
    rig.bind_session("ses_final_retry");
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
    assert_eq!(rig.telegram.sent_non_marker_messages().len(), 1);
    let items = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].attempts, 1);
    assert_eq!(items[0].last_error_kind.as_deref(), Some("server_error"));
    let retry_at = items[0].next_attempt_at;
    assert!(retry_at > 0);

    // Must not retry before the scheduled backoff time.
    let early = drain_outbox_at(&rig.dialogue, retry_at - 1).await;
    assert_eq!(early.claimed, 0);
    assert_eq!(rig.telegram.sent_non_marker_messages().len(), 1);

    // Reconciliation while the final answer is queued must neither duplicate
    // the row nor query/rewrite the run from OpenCode.
    rig.opencode.set_active_sessions(&[]);
    rig.dialogue
        .reconcile()
        .await
        .expect("reconcile while outbox-owned");
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(
        lock_store(&rig.store).list_outbox().expect("outbox").len(),
        1
    );
    assert_eq!(rig.telegram.sent_non_marker_messages().len(), 1);
    assert_eq!(rig.messages_requests(&session_id), 1);

    let due = drain_outbox_at(&rig.dialogue, retry_at).await;
    assert_eq!(due.delivered, 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let successful = rig
        .telegram
        .sent_non_marker_messages()
        .into_iter()
        .filter(|message| message["text"] == json!(FINAL_ANSWER))
        .count();
    assert_eq!(
        successful, 2,
        "one failed attempt and one successful delivery"
    );
    let item = &lock_store(&rig.store).list_outbox().expect("outbox")[0];
    assert_eq!(item.payload, None);
    assert_eq!(item.attempts, 2);

    rig.dialogue.reconcile().await.expect("idle reconcile");
    assert_eq!(rig.telegram.sent_non_marker_messages().len(), 2);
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

    let sent = rig.telegram.sent_non_marker_messages();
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

    let sent = rig.telegram.sent_non_marker_messages();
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

    let sent = rig.telegram.sent_non_marker_messages();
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
async fn non_parse_400_html_error_fails_permanently_without_plain_retry() {
    let rig = DialogueRig::new().await;
    rig.bind_session("ses_non_parse");
    rig.handle(103, Some("hello")).await;
    let session_id = rig.session().expect("session");
    rig.telegram
        .fail_next_send(400, "Bad Request: chat not found");

    rig.complete_with_answer(&session_id, "**bold**").await;

    let sent = rig.telegram.sent_non_marker_messages();
    assert_eq!(
        sent.len(),
        2,
        "one failed HTML attempt plus one honest failure notice"
    );
    assert_eq!(sent[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert_eq!(sent[1]["text"], json!(FINAL_ANSWER_DELIVERY_FAILED_NOTICE));
    assert_eq!(rig.run(1).status, RunStatus::Failed);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let items = lock_store(&rig.store).list_outbox().expect("outbox");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].last_error_kind.as_deref(), Some("api_bad_request"));
    assert_eq!(items[0].payload, None);
    assert_eq!(items[1].status, ghost_link_store::OutboxStatus::Done);
    assert_eq!(items[1].purpose, ghost_link_store::OutboxPurpose::RunNotice);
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
        rig.telegram.sent_non_marker_messages().is_empty(),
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
        .fail_next_document(400, "Bad Request: file is too big");

    rig.complete_with_answer(&session_id, &answer).await;

    let document_requests = rig
        .telegram
        .requests()
        .into_iter()
        .filter(|request| request.path() == "/bottest-token/sendDocument")
        .count();
    assert_eq!(document_requests, 1);
    let sent = rig.telegram.sent_non_marker_messages();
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

    let sent = rig.telegram.sent_non_marker_messages();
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
            attachments: Vec::new(),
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

    let sent = rig.telegram.sent_non_marker_messages();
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
    let malformed_form: ServerEvent = serde_json::from_value(json!({
        "id": "evt_form",
        "type": "form.created",
        "data": { "unexpected": "sensitive payload" }
    }))
    .expect("parse malformed form event");
    rig.dialogue
        .handle_server_event(&malformed_form)
        .await
        .expect("malformed form event ignored safely");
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
    let rig = DialogueRig::with_ttl(SHORT_TTL_TEST_SECS).await;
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

    wait_for(EXPIRY_WAIT_TIMEOUT, || {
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
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PERMISSION_EXPIRED_NOTICE),
        "expired notice missing: {:?}",
        rig.telegram.sent_non_marker_texts()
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
    let rig = DialogueRig::with_ttl(SHORT_TTL_TEST_SECS).await;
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

    wait_for(EXPIRY_WAIT_TIMEOUT, || {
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
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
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
            .sent_non_marker_texts()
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
            .sent_non_marker_texts()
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
                attachments: Vec::new(),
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
                form_id: None,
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
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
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

fn form_field(
    key: &str,
    title: &str,
    description: Option<&str>,
    options: Value,
    custom: bool,
) -> Value {
    json!({
        "key": key,
        "title": title,
        "description": description,
        "type": "string",
        "options": options,
        "custom": custom
    })
}

fn form_options(options: &[(&str, &str, Option<&str>)]) -> Value {
    Value::Array(
        options
            .iter()
            .map(|(value, label, description)| {
                json!({ "value": value, "label": label, "description": description })
            })
            .collect(),
    )
}

fn form_created_event(form_id: &str, session_id: &str, title: &str, fields: Value) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_form_created",
        "type": "form.created",
        "location": { "directory": PROJECT_DIR },
        "data": {
            "form": {
                "id": form_id,
                "sessionID": session_id,
                "title": title,
                "metadata": { "kind": "question" },
                "fields": fields
            }
        }
    }))
    .expect("parse form.created event")
}

fn form_replied_event(form_id: &str, session_id: &str) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_form_replied",
        "type": "form.replied",
        "data": {
            "id": form_id,
            "sessionID": session_id,
            "answer": { "q0": "Alpha" }
        }
    }))
    .expect("parse form.replied event")
}

fn form_cancelled_event(form_id: &str, session_id: &str) -> ServerEvent {
    serde_json::from_value(json!({
        "id": "evt_form_cancelled",
        "type": "form.cancelled",
        "data": { "id": form_id, "sessionID": session_id }
    }))
    .expect("parse form.cancelled event")
}

fn accepted_form_option_callback(
    key: &str,
    option_index: usize,
    from_id: u64,
    chat_id: i64,
) -> AcceptedCallback {
    let data = CallbackAction::form_option_callback_data(key, option_index)
        .expect("build form option callback data");
    let query = CallbackQueryUpdate {
        update_id: 901,
        callback_query_id: "callback-form".to_owned(),
        from_id: Some(from_id),
        chat_id: Some(chat_id),
        message_id: Some(1),
        chat_kind: Some(ChatKind::Private),
        data: Some(data),
    };
    match admit_callback(&query, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
        CallbackAdmission::Accepted(accepted) => accepted,
        CallbackAdmission::Rejected(reason) => panic!("form callback must pass ingress: {reason}"),
    }
}

fn form_pending(rig: &DialogueRig, form_id: &str) -> PendingForm {
    lock_store(&rig.store)
        .get_pending_form(form_id)
        .expect("get form")
        .expect("form exists")
}

fn form_action_for(rig: &DialogueRig, key: &str) -> PendingAction {
    lock_store(&rig.store)
        .get_pending_action(key)
        .expect("get form action")
        .expect("form action exists")
}

fn form_cancel_key(keyboard: &Value) -> String {
    button_data(keyboard, FORM_CANCEL_BUTTON_TEXT)
        .strip_prefix("fc:")
        .expect("fc prefix")
        .to_owned()
}

fn form_option_button_data(keyboard: &Value, label: &str) -> (String, usize) {
    let data = button_data(keyboard, label);
    match CallbackAction::parse_callback_data(&data) {
        Some((CallbackAction::FormOption, key, Some(index))) => (key, index),
        other => panic!("unexpected form option callback data {data:?}: {other:?}"),
    }
}

fn response_query_value(target: &str, name: &str) -> Option<String> {
    let url = Url::parse(&format!("http://127.0.0.1{target}")).expect("parse request target");
    url.query_pairs()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.into_owned())
}

fn assert_no_form_backend_calls(rig: &DialogueRig) {
    assert!(
        rig.opencode.form_reply_requests().is_empty(),
        "unexpected reply_form call: {:?}",
        rig.opencode.form_reply_requests()
    );
    assert!(
        rig.opencode.form_cancel_requests().is_empty(),
        "unexpected cancel_form call: {:?}",
        rig.opencode.form_cancel_requests()
    );
}

#[tokio::test]
async fn form_created_renders_escaped_full_form_buttons_and_dedups() {
    let rig = DialogueRig::new().await;
    rig.bind_session("ses_form_escaped");
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let fields = json!([
        form_field(
            "q0",
            "<b>Pick & choose</b>",
            Some("A < B & C"),
            form_options(&[
                ("alpha-value", "Alpha <1>", Some("First & option")),
                ("beta-value", "Beta", Some("Second > option")),
            ]),
            true,
        ),
        form_field("q1", "Notes", Some("Write <text>"), json!([]), false,),
    ]);
    let event = form_created_event("frm_escaped", &session_id, "<i>Form & title</i>", fields);

    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("form.created");

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    let text = keyboards[0]["text"].as_str().expect("form text");
    assert_balanced_telegram_html(text);
    assert!(
        text.contains("&lt;i&gt;Form &amp; title&lt;/i&gt;"),
        "{text}"
    );
    assert!(
        text.contains("&lt;b&gt;Pick &amp; choose&lt;/b&gt;"),
        "{text}"
    );
    assert!(text.contains("A &lt; B &amp; C"), "{text}");
    assert!(text.contains("Alpha &lt;1&gt;"), "{text}");
    assert!(text.contains("First &amp; option"), "{text}");
    assert!(text.contains("Second &gt; option"), "{text}");
    assert!(text.contains("Write &lt;text&gt;"), "{text}");
    assert!(text.contains("Answer with a free-text message."), "{text}");
    assert!(
        text.contains("Choose an option or reply with a free-text message."),
        "{text}"
    );
    assert!(
        !text.contains("<i>Form"),
        "raw title must be escaped: {text}"
    );
    assert!(
        !text.contains("<b>Pick"),
        "raw field title must be escaped: {text}"
    );

    let keyboard = &keyboards[0]["reply_markup"];
    let (alpha_key, alpha_index) = form_option_button_data(keyboard, "Alpha <1>");
    let (beta_key, beta_index) = form_option_button_data(keyboard, "Beta");
    let cancel_key = form_cancel_key(keyboard);
    assert_eq!(alpha_index, 0);
    assert_eq!(beta_index, 1);
    assert_eq!(alpha_key, beta_key);
    assert_eq!(alpha_key, cancel_key);
    assert_eq!(alpha_key.len(), 32);
    let data = button_data(keyboard, "Alpha <1>");
    assert!(data.starts_with("fo:") && data.ends_with(":0"));
    assert!(data.len() <= 64);
    let cancel_data = button_data(keyboard, FORM_CANCEL_BUTTON_TEXT);
    assert_eq!(cancel_data, format!("fc:{alpha_key}"));

    let form = form_pending(&rig, "frm_escaped");
    assert_eq!(form.status, FormStatus::Active);
    assert_eq!(form.chat_id, CHAT_ID);
    assert_eq!(form.from_id, OWNER_ID);
    assert_eq!(form.current_field, 0);
    assert!(form.answers.is_empty());
    assert_eq!(form.fields.len(), 2);
    assert_eq!(form.fields[0].options[0].value, "alpha-value");
    assert_eq!(form.message_id, Some(101));
    let form_debug = format!("{form:?}");
    assert!(form_debug.contains("[REDACTED]"), "{form_debug}");
    for secret in [
        "Form & title",
        "Pick & choose",
        "A < B & C",
        "Alpha <1>",
        "First & option",
        "Write <text>",
    ] {
        assert!(
            !form_debug.contains(secret),
            "leaked {secret}: {form_debug}"
        );
    }

    let action = form_action_for(&rig, &alpha_key);
    assert_eq!(action.kind, PENDING_ACTION_KIND_FORM_CHOICE);
    assert_eq!(action.form_id.as_deref(), Some("frm_escaped"));
    assert_eq!(action.session_id.as_deref(), Some(session_id.as_str()));
    assert_eq!(action.chat_id, CHAT_ID);
    assert_eq!(action.from_id, OWNER_ID);
    assert_eq!(action.prompt_text, "");
    assert_eq!(action.message_id, Some(101));
    assert_eq!(action.expires_at - action.created_at, 300);
    assert_eq!(action.consumed_at, None);
    let action_debug = format!("{action:?}");
    assert!(!action_debug.contains(&alpha_key), "{action_debug}");
    assert!(action_debug.contains("[REDACTED]"));

    // Duplicate delivery is ignored without duplicate UI or actions.
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("duplicate form.created");
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("form actions")
            .len(),
        1
    );

    // Forms for sessions without an active run, empty IDs, malformed payloads,
    // and unknown form events are ignored safely.
    let unknown_session = form_created_event(
        "frm_no_run",
        "ses_without_run",
        "Ignored form",
        json!([form_field("q0", "Ignored", None, json!([]), true)]),
    );
    rig.dialogue
        .handle_server_event(&unknown_session)
        .await
        .expect("no active run ignored");
    let malformed: ServerEvent = serde_json::from_value(json!({
        "id": "evt_bad_form",
        "type": "form.created",
        "data": { "form": { "unexpected": "sensitive" } }
    }))
    .expect("parse malformed form");
    rig.dialogue
        .handle_server_event(&malformed)
        .await
        .expect("malformed form ignored");
    let empty_ids: ServerEvent = serde_json::from_value(json!({
        "id": "evt_empty_form",
        "type": "form.created",
        "data": { "form": { "id": " ", "sessionID": "", "title": "x", "fields": [] } }
    }))
    .expect("parse empty ids");
    rig.dialogue
        .handle_server_event(&empty_ids)
        .await
        .expect("empty ids ignored");
    let unknown_kind: ServerEvent = serde_json::from_value(json!({
        "id": "evt_unknown_form",
        "type": "form.updated",
        "data": { "content": "must not appear" }
    }))
    .expect("parse unknown form event");
    rig.dialogue
        .handle_server_event(&unknown_kind)
        .await
        .expect("unknown form event ignored");
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("form actions")
            .len(),
        1
    );
    assert_eq!(
        lock_store(&rig.store)
            .list_active_forms()
            .expect("active forms")
            .len(),
        1
    );
}

#[tokio::test]
async fn long_form_document_precedes_controls_and_delivery_failures_cancel_fail_safe() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let long_description = format!("START-MARKER {} END-MARKER", "x".repeat(4_000));
    let fields = json!([form_field(
        "q0",
        "Long question",
        Some(&long_description),
        form_options(&[
            ("Alpha", "Alpha <label>", Some("Option <desc>")),
            ("Beta", "Beta", None)
        ]),
        true,
    )]);
    let event = form_created_event("frm_long", &session_id, "Long <form>", fields);
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("long form");

    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert_eq!(documents[0].chat_id, CHAT_ID);
    assert!(
        documents[0]
            .filename
            .starts_with(FORM_REQUEST_DOCUMENT_PREFIX)
    );
    assert!(documents[0].filename.ends_with(".txt"));
    let filename = documents[0].filename.clone();
    assert!(
        filename[FORM_REQUEST_DOCUMENT_PREFIX.len()..filename.len() - 4]
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit()),
        "document suffix must be safe hex: {filename}"
    );
    assert_eq!(
        documents[0].caption.as_deref(),
        Some(FORM_REQUEST_DOCUMENT_CAPTION)
    );
    let document_text = String::from_utf8(documents[0].bytes.clone()).expect("UTF-8 document");
    assert!(document_text.contains("Long <form>"));
    assert!(document_text.contains(&long_description));
    assert!(document_text.contains("Alpha <label>"));
    assert!(document_text.contains("Option <desc>"));
    assert!(document_text.contains("Choose an option or reply with a free-text message."));

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    let controls_text = keyboards[0]["text"].as_str().expect("controls text");
    assert!(
        controls_text.contains("The full form is attached above."),
        "{controls_text}"
    );
    assert!(
        controls_text.len() < 500,
        "controls prompt should stay short"
    );
    let key = form_cancel_key(&keyboards[0]["reply_markup"]);
    assert!(form_action_for(&rig, &key).message_id.is_some());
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
    assert!(rig.opencode.form_cancel_requests().is_empty());

    // Document upload failure: no controls are sent and the form is cancelled.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.telegram.fail_next_document(500, "upload failed");
    let event = form_created_event(
        "frm_long_fail",
        &session_id,
        "Long <form>",
        json!([form_field(
            "q0",
            "Long",
            Some(&long_description),
            json!([]),
            true
        )]),
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("failed document");
    assert!(
        rig.telegram.keyboard_messages().is_empty(),
        "answer controls must not be sent after document failure"
    );
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert_eq!(
        response_query_value(&rig.opencode.form_cancel_requests()[0].target, "message").as_deref(),
        Some(FORM_DELIVERY_FAILED_CANCEL_MESSAGE)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_REQUEST_DOCUMENT_FAILED_CANCELLED_NOTICE)
    );
    assert_eq!(
        form_pending(&rig, "frm_long_fail").status,
        FormStatus::Cancelled
    );
    assert!(form_pending(&rig, "frm_long_fail").title.is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("actions")
            .is_empty()
    );
    assert!(rig.opencode.form_reply_requests().is_empty());

    // Controls send failure: no controls delivered, local state cancelled, and
    // OpenCode is asked to cancel once.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.telegram.fail_next_send(500, "send failed");
    let event = form_created_event(
        "frm_controls_fail",
        &session_id,
        "Short form",
        json!([form_field(
            "q0",
            "Pick",
            None,
            form_options(&[("Alpha", "Alpha", None)]),
            true
        )]),
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("failed controls");
    assert!(
        rig.telegram
            .successful_non_marker_messages()
            .iter()
            .all(|message| message.get("reply_markup").is_none()),
        "no keyboard message may be delivered on controls failure"
    );
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert_eq!(
        response_query_value(&rig.opencode.form_cancel_requests()[0].target, "message").as_deref(),
        Some(FORM_DELIVERY_FAILED_CANCEL_MESSAGE)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_REQUEST_CONTROLS_FAILED_CANCELLED_NOTICE)
    );
    assert_eq!(
        form_pending(&rig, "frm_controls_fail").status,
        FormStatus::Cancelled
    );
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("actions")
            .is_empty()
    );
    assert!(rig.opencode.form_reply_requests().is_empty());
}

#[tokio::test]
async fn form_option_callbacks_advance_multi_field_submit_once_and_reject_invalid() {
    let rig = DialogueRig::new().await;
    rig.bind_session("ses_form_multi");
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let fields = json!([
        form_field(
            "q0",
            "Choose first",
            None,
            form_options(&[("Alpha", "Alpha", None), ("Beta", "Beta", None)]),
            false,
        ),
        form_field(
            "q1",
            "Choose second",
            None,
            form_options(&[("Gamma", "Gamma", None), ("Delta", "Delta", None)]),
            false,
        ),
    ]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_multi",
            &session_id,
            "Multi form",
            fields,
        ))
        .await
        .expect("form created");
    let first_keyboard = rig.telegram.last_reply_markup().expect("first keyboard");
    let first_key = form_cancel_key(&first_keyboard);
    let first_message = form_action_for(&rig, &first_key)
        .message_id
        .expect("first message id");

    // Wrong user and wrong chat are rejected without consuming or calling OpenCode.
    for (from_id, chat_id) in [(OTHER_CHAT_ID as u64, CHAT_ID), (OWNER_ID, OTHER_CHAT_ID)] {
        let callback = accepted_form_option_callback(&first_key, 0, from_id, chat_id);
        rig.dialogue
            .handle_callback(&callback)
            .await
            .expect("unauthorized option");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );
    }
    assert_eq!(
        form_action_for(&rig, &first_key).consumed_at,
        None,
        "unauthorized callbacks must not consume"
    );
    assert_no_form_backend_calls(&rig);
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);

    // Wrong prefix/kind never consumes the form action or the other action.
    let busy_key = "dddddddddddddddddddddddddddddd01";
    lock_store(&rig.store)
        .create_pending_action(&pending_for(
            busy_key,
            OWNER_ID,
            CHAT_ID,
            &session_id,
            "busy prompt",
            1,
            9_999,
        ))
        .expect("busy action");
    let wrong_prefix = accepted_callback(CallbackAction::Queue, &first_key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&wrong_prefix)
        .await
        .expect("wrong prefix");
    assert_eq!(form_action_for(&rig, &first_key).consumed_at, None);
    let wrong_kind = accepted_callback(CallbackAction::FormCancel, busy_key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&wrong_kind)
        .await
        .expect("wrong kind");
    assert_eq!(
        lock_store(&rig.store)
            .get_pending_action(busy_key)
            .expect("busy")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_no_form_backend_calls(&rig);

    // Invalid option index is rejected without consuming the action.
    let invalid_index = accepted_form_option_callback(&first_key, 99, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&invalid_index)
        .await
        .expect("invalid index");
    assert_eq!(form_action_for(&rig, &first_key).consumed_at, None);
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);

    // Valid first-field option advances and sends a fresh next-field prompt.
    let first_choice = accepted_form_option_callback(&first_key, 1, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&first_choice)
        .await
        .expect("first option");
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_FORM_OPTION_RECORDED_REPLY)
    );
    assert_eq!(rig.telegram.keyboard_messages().len(), 2);
    assert_edit_removed_keyboard(&rig, CHAT_ID, first_message).await;
    let second_keyboard = rig.telegram.last_reply_markup().expect("second keyboard");
    let second_key = form_cancel_key(&second_keyboard);
    assert_ne!(second_key, first_key);
    assert_eq!(
        form_option_button_data(&second_keyboard, "Gamma"),
        (second_key.clone(), 0)
    );
    assert_eq!(
        form_option_button_data(&second_keyboard, "Delta"),
        (second_key.clone(), 1)
    );
    let second_text = rig
        .telegram
        .keyboard_messages()
        .last()
        .expect("second message")["text"]
        .as_str()
        .expect("text")
        .to_owned();
    assert!(second_text.contains("Question 2 of 2"), "{second_text}");
    assert!(second_text.contains("Choose second"), "{second_text}");
    let form = form_pending(&rig, "frm_multi");
    assert_eq!(form.current_field, 1);
    assert_eq!(form.answers.get("q0"), Some(&json!("Beta")));
    assert_eq!(form.message_id, Some(102));
    assert!(form_action_for(&rig, &first_key).consumed_at.is_some());
    let second_action = form_action_for(&rig, &second_key);
    assert_eq!(second_action.consumed_at, None);
    assert_eq!(second_action.message_id, Some(102));
    assert_no_form_backend_calls(&rig);

    // Double click / stale first key is rejected without changing state.
    let stale_click = accepted_form_option_callback(&first_key, 0, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&stale_click)
        .await
        .expect("stale option");
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    assert_eq!(rig.telegram.keyboard_messages().len(), 2);
    assert_no_form_backend_calls(&rig);

    // Final field submits one complete answer map and settles local state.
    let final_choice = accepted_form_option_callback(&second_key, 0, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&final_choice)
        .await
        .expect("final option");
    let replies = rig.opencode.form_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/form/frm_multi/reply")
    );
    assert_eq!(
        replies[0].json(),
        json!({ "answer": { "q0": "Beta", "q1": "Gamma" } })
    );
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_FORM_SUBMITTED_REPLY)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, 102).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_ANSWER_SUBMITTED_NOTICE)
    );
    let settled = form_pending(&rig, "frm_multi");
    assert_eq!(settled.status, FormStatus::Settled);
    assert!(settled.title.is_empty());
    assert!(settled.fields.is_empty());
    assert!(settled.answers.is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("actions")
            .is_empty()
    );
    assert!(rig.opencode.form_cancel_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    // Double click on the final option never calls reply_form twice.
    rig.dialogue
        .handle_callback(&final_choice)
        .await
        .expect("double final option");
    assert_eq!(rig.opencode.form_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn form_reply_failure_is_reported_once_clears_state_and_never_retries() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.fail_form_reply(500);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_fail_reply",
            &session_id,
            "Reply failure form",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("Alpha", "Alpha", None)]),
                false,
            )]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("msg id");
    let callback = accepted_form_option_callback(&key, 0, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("option submit failure");

    let replies = rig.opencode.form_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(replies[0].json(), json!({ "answer": { "q0": "Alpha" } }));
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_FORM_SUBMIT_FAILED_REPLY)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_SUBMIT_FAILED_NOTICE)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    let form = form_pending(&rig, "frm_fail_reply");
    assert_eq!(form.status, FormStatus::Cancelled);
    assert!(form.title.is_empty());
    assert!(form.answers.is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("actions")
            .is_empty()
    );

    // No automatic or manual retry via double click.
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("double click after failure");
    assert_eq!(rig.opencode.form_reply_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn free_text_form_routes_owner_text_multifield_and_reminds_option_only() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let fields = json!([
        form_field("q0", "Describe it", Some("Type anything"), json!([]), true),
        form_field(
            "q1",
            "Pick one",
            None,
            form_options(&[("Alpha", "Alpha", None), ("Beta", "Beta", None)]),
            false,
        ),
    ]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_text_multi",
            &session_id,
            "Text then option",
            fields,
        ))
        .await
        .expect("form created");
    let first_keyboard = rig.telegram.last_reply_markup().expect("first keyboard");
    assert_eq!(
        first_keyboard["inline_keyboard"]
            .as_array()
            .expect("rows")
            .iter()
            .flat_map(|row| row.as_array().expect("row"))
            .count(),
        1,
        "free-text field must only show Cancel"
    );
    let first_key = form_cancel_key(&first_keyboard);
    let first_message = form_action_for(&rig, &first_key)
        .message_id
        .expect("first message id");
    let first_text = rig
        .telegram
        .keyboard_messages()
        .last()
        .expect("first form message")["text"]
        .as_str()
        .expect("text")
        .to_owned();
    assert!(first_text.contains("free-text"), "{first_text}");

    // Owner text is routed to the form instead of becoming a prompt/busy choice
    // even though the run is active.
    rig.handle(2, Some("my private form answer")).await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(
        rig.telegram
            .successful_non_marker_messages()
            .iter()
            .all(|message| message.get("reply_markup").is_none()
                || message["reply_markup"]["inline_keyboard"]
                    .as_array()
                    .is_some_and(|rows| rows.iter().all(|row| {
                        row.as_array().is_some_and(|buttons| {
                            buttons.iter().all(|button| {
                                button["text"].as_str() == Some(FORM_CANCEL_BUTTON_TEXT)
                                    || button["text"].as_str() == Some("Alpha")
                                    || button["text"].as_str() == Some("Beta")
                            })
                        })
                    }))),
        "no busy Queue/Interrupt keyboard should be created"
    );
    assert_eq!(rig.telegram.keyboard_messages().len(), 2);
    assert_edit_removed_keyboard(&rig, CHAT_ID, first_message).await;
    let second_keyboard = rig.telegram.last_reply_markup().expect("second keyboard");
    let second_key = form_cancel_key(&second_keyboard);
    assert_eq!(
        form_option_button_data(&second_keyboard, "Alpha"),
        (second_key.clone(), 0)
    );
    let form = form_pending(&rig, "frm_text_multi");
    assert_eq!(form.current_field, 1);
    assert_eq!(
        form.answers.get("q0"),
        Some(&json!("my private form answer"))
    );
    let debug = format!("{form:?}");
    assert!(!debug.contains("my private form answer"), "{debug}");
    assert_no_form_backend_calls(&rig);

    // Text on an option-only field gets a reminder, not a prompt or busy action.
    rig.handle(3, Some("not an option")).await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_OPTION_ONLY_REMINDER)
    );
    assert_eq!(rig.telegram.keyboard_messages().len(), 2);
    assert_eq!(form_pending(&rig, "frm_text_multi").current_field, 1);
    assert_eq!(form_action_for(&rig, &second_key).consumed_at, None);
    assert_no_form_backend_calls(&rig);

    // Choosing the option submits both accumulated answers once.
    let choice = accepted_form_option_callback(&second_key, 0, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&choice)
        .await
        .expect("final option");
    let replies = rig.opencode.form_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].json(),
        json!({ "answer": { "q0": "my private form answer", "q1": "Alpha" } })
    );
    assert_eq!(
        form_pending(&rig, "frm_text_multi").status,
        FormStatus::Settled
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_ANSWER_SUBMITTED_NOTICE)
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(rig.opencode.form_cancel_requests().is_empty());
}

#[tokio::test]
async fn slash_commands_remain_commands_during_form_and_terminal_run_clears_form_ui() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_cmd",
            &session_id,
            "Free text",
            json!([form_field("q0", "Answer", None, json!([]), true)]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("msg id");

    rig.handle(2, Some("/status")).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text.contains("GhostLink is running."))
    );
    assert_eq!(form_pending(&rig, "frm_cmd").status, FormStatus::Active);
    assert_eq!(form_action_for(&rig, &key).consumed_at, None);
    assert_no_form_backend_calls(&rig);

    rig.handle(3, Some("/cancel")).await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(form_pending(&rig, "frm_cmd").status, FormStatus::Active);

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    let form = form_pending(&rig, "frm_cmd");
    assert_eq!(form.status, FormStatus::Cancelled);
    assert!(form.title.is_empty());
    assert!(form.answers.is_empty());
    assert!(form_action_for(&rig, &key).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == RUN_ABORTED_NOTICE)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == CANCEL_REQUESTED_REPLY)
    );
    assert_no_form_backend_calls(&rig);

    // Completed runs also clear form UI without replying or cancelling.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_done",
            &session_id,
            "Free text",
            json!([form_field("q0", "Answer", None, json!([]), true)]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("msg id");
    rig.complete_with_answer(&session_id, "done answer").await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(form_pending(&rig, "frm_done").status, FormStatus::Cancelled);
    assert!(form_action_for(&rig, &key).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert_no_form_backend_calls(&rig);
}

#[tokio::test]
async fn form_cancel_button_calls_cancel_form_once_and_handles_failures_gracefully() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_cancel",
            &session_id,
            "Cancel form",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("Alpha", "Alpha", None)]),
                true,
            )]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("msg id");

    for (from_id, chat_id) in [(OTHER_CHAT_ID as u64, CHAT_ID), (OWNER_ID, OTHER_CHAT_ID)] {
        let unauthorized = accepted_callback(CallbackAction::FormCancel, &key, from_id, chat_id);
        rig.dialogue
            .handle_callback(&unauthorized)
            .await
            .expect("unauthorized cancel");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );
    }
    assert_eq!(form_action_for(&rig, &key).consumed_at, None);
    assert_eq!(form_pending(&rig, "frm_cancel").status, FormStatus::Active);
    assert_no_form_backend_calls(&rig);

    let busy_key = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    lock_store(&rig.store)
        .create_pending_action(&pending_for(
            busy_key,
            OWNER_ID,
            CHAT_ID,
            &session_id,
            "busy",
            1,
            9_999,
        ))
        .expect("busy");
    let wrong_kind = accepted_callback(CallbackAction::FormCancel, busy_key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&wrong_kind)
        .await
        .expect("wrong kind");
    assert_eq!(
        lock_store(&rig.store)
            .get_pending_action(busy_key)
            .expect("busy")
            .expect("exists")
            .consumed_at,
        None
    );
    assert_eq!(form_action_for(&rig, &key).consumed_at, None);

    let cancel = accepted_callback(CallbackAction::FormCancel, &key, OWNER_ID, CHAT_ID);
    rig.dialogue.handle_callback(&cancel).await.expect("cancel");
    let cancels = rig.opencode.form_cancel_requests();
    assert_eq!(cancels.len(), 1);
    assert_eq!(
        cancels[0].path(),
        format!("/api/session/{session_id}/form/frm_cancel")
    );
    assert_eq!(
        response_query_value(&cancels[0].target, "message").as_deref(),
        Some(FORM_CANCEL_MESSAGE)
    );
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_FORM_CANCELLED_REPLY)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_CANCELLED_NOTICE)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    let form = form_pending(&rig, "frm_cancel");
    assert_eq!(form.status, FormStatus::Cancelled);
    assert!(form.title.is_empty());
    assert!(form.fields.is_empty());
    assert!(!form.form_id.is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("actions")
            .is_empty()
    );
    assert!(rig.opencode.form_reply_requests().is_empty());

    rig.dialogue
        .handle_callback(&cancel)
        .await
        .expect("double cancel");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );

    // Cancellation API failure: local state is still cleared, reported honestly,
    // and never retried.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.fail_form_cancel(500);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_cancel_fail",
            &session_id,
            "Cancel failure",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("A", "A", None)]),
                true
            )]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("msg id");
    let cancel = accepted_callback(CallbackAction::FormCancel, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&cancel)
        .await
        .expect("cancel failure");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_FORM_CANCEL_FAILED_REPLY)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_CANCEL_FAILED_NOTICE)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert_eq!(
        form_pending(&rig, "frm_cancel_fail").status,
        FormStatus::Cancelled
    );
    rig.dialogue
        .handle_callback(&cancel)
        .await
        .expect("double cancel after failure");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);

    // Already-settled 409 race is reported gracefully and cleaned locally.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.fail_form_cancel(409);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_cancel_race",
            &session_id,
            "Cancel race",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("A", "A", None)]),
                true
            )]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let cancel = accepted_callback(CallbackAction::FormCancel, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&cancel)
        .await
        .expect("cancel race");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_FORM_ALREADY_SETTLED_REPLY)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_ALREADY_SETTLED_NOTICE)
    );
    assert_eq!(
        form_pending(&rig, "frm_cancel_race").status,
        FormStatus::Cancelled
    );
}

#[tokio::test]
async fn form_expiry_cancels_once_clears_state_and_rejects_late_callbacks() {
    let rig = DialogueRig::with_ttl(SHORT_TTL_TEST_SECS).await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_expire",
            &session_id,
            "Expiring form",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("Alpha", "Alpha", None)]),
                false,
            )]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("msg id");

    wait_for(EXPIRY_WAIT_TIMEOUT, || {
        rig.opencode.form_cancel_requests().len() == 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    let cancels = rig.opencode.form_cancel_requests();
    assert_eq!(cancels.len(), 1);
    assert_eq!(
        response_query_value(&cancels[0].target, "message").as_deref(),
        Some(FORM_EXPIRED_CANCEL_MESSAGE)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_EXPIRED_NOTICE)
    );
    let form = form_pending(&rig, "frm_expire");
    assert_eq!(form.status, FormStatus::Cancelled);
    assert!(form.title.is_empty());
    assert!(form.answers.is_empty());
    assert!(form_action_for(&rig, &key).consumed_at.is_some());
    assert!(rig.opencode.form_reply_requests().is_empty());

    // Late option and cancel clicks never send a second request.
    let late_option = accepted_form_option_callback(&key, 0, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&late_option)
        .await
        .expect("late option");
    let late_cancel = accepted_callback(CallbackAction::FormCancel, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&late_cancel)
        .await
        .expect("late cancel");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert!(rig.opencode.form_reply_requests().is_empty());
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn expired_form_option_callback_cancels_once_without_answering() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let key = "abababababababababababababababab";
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_secs() as i64;
    lock_store(&rig.store)
        .create_pending_form(&NewPendingForm {
            form_id: "frm_stale".to_owned(),
            session_id: session_id.clone(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            title: "Stale form".to_owned(),
            fields: vec![PendingFormField {
                key: "q0".to_owned(),
                title: "Pick".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: false,
            }],
            created_at: now - 500,
            expires_at: now - 100,
        })
        .expect("persisted form");
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: Some(555),
            permission: None,
            form_id: Some("frm_stale".to_owned()),
            created_at: now - 500,
            expires_at: now - 100,
        })
        .expect("persisted action");
    let callback = accepted_form_option_callback(key, 0, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("expired option");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert_eq!(
        response_query_value(&rig.opencode.form_cancel_requests()[0].target, "message").as_deref(),
        Some(FORM_EXPIRED_CANCEL_MESSAGE)
    );
    assert!(rig.opencode.form_reply_requests().is_empty());
    assert_eq!(
        form_pending(&rig, "frm_stale").status,
        FormStatus::Cancelled
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, 555).await;
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_EXPIRED_NOTICE)
    );
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn reconcile_expires_persisted_form_resumes_prompt_and_cleans_submitting_form() {
    // Expired persisted form cancels once.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_secs() as i64;
    let key = "acacacacacacacacacacacacacacacac";
    lock_store(&rig.store)
        .create_pending_form(&NewPendingForm {
            form_id: "frm_reconcile_exp".to_owned(),
            session_id: session_id.clone(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            title: "Expired persisted".to_owned(),
            fields: vec![PendingFormField {
                key: "q0".to_owned(),
                title: "Pick".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: false,
            }],
            created_at: now - 500,
            expires_at: now - 100,
        })
        .expect("persisted form");
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: Some(601),
            permission: None,
            form_id: Some("frm_reconcile_exp".to_owned()),
            created_at: now - 500,
            expires_at: now - 100,
        })
        .expect("persisted action");
    rig.dialogue.reconcile().await.expect("reconcile");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);
    assert_eq!(
        response_query_value(&rig.opencode.form_cancel_requests()[0].target, "message").as_deref(),
        Some(FORM_EXPIRED_CANCEL_MESSAGE)
    );
    assert_eq!(
        form_pending(&rig, "frm_reconcile_exp").status,
        FormStatus::Cancelled
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, 601).await;
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_EXPIRED_NOTICE)
    );
    rig.dialogue.reconcile().await.expect("second reconcile");
    assert_eq!(rig.opencode.form_cancel_requests().len(), 1);

    // Active persisted form with an undelivered prompt is resumed once.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_secs() as i64;
    let key = "adadadadadadadadadadadadadadadad";
    lock_store(&rig.store)
        .create_pending_form(&NewPendingForm {
            form_id: "frm_reconcile_resume".to_owned(),
            session_id: session_id.clone(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            title: "Resume form".to_owned(),
            fields: vec![PendingFormField {
                key: "q0".to_owned(),
                title: "Resume question".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: false,
            }],
            created_at: now,
            expires_at: now + 300,
        })
        .expect("persisted form");
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: None,
            permission: None,
            form_id: Some("frm_reconcile_resume".to_owned()),
            created_at: now,
            expires_at: now + 300,
        })
        .expect("persisted action");
    rig.dialogue.reconcile().await.expect("reconcile resume");
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    assert!(
        form_action_for(&rig, key).message_id.is_some(),
        "resumed prompt message id must be persisted"
    );
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    assert_eq!(form_cancel_key(&keyboard), key);
    assert_eq!(
        rig.telegram.keyboard_messages()[0]["parse_mode"],
        json!(FORMATTED_PARSE_MODE)
    );
    rig.dialogue.reconcile().await.expect("second reconcile");
    assert_eq!(
        rig.telegram.keyboard_messages().len(),
        1,
        "delivered prompt must not be resent"
    );
    assert_no_form_backend_calls(&rig);

    // A form left in `submitting` after a crash is cleaned without resubmission.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("time")
        .as_secs() as i64;
    let key = "aeaeaeaeaeaeaeaeaeaeaeaeaeaeaeae";
    lock_store(&rig.store)
        .create_pending_form(&NewPendingForm {
            form_id: "frm_submitting".to_owned(),
            session_id: session_id.clone(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            title: "Submitting form".to_owned(),
            fields: vec![PendingFormField {
                key: "q0".to_owned(),
                title: "Pick".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: false,
            }],
            created_at: now,
            expires_at: now + 300,
        })
        .expect("form");
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: Some(603),
            permission: None,
            form_id: Some("frm_submitting".to_owned()),
            created_at: now,
            expires_at: now + 300,
        })
        .expect("action");
    lock_store(&rig.store)
        .set_pending_form_message_id("frm_submitting", 603)
        .expect("form message");
    let submitted = lock_store(&rig.store)
        .answer_form_option_by_key(
            key,
            OWNER_ID,
            CHAT_ID,
            0,
            "afafafafafafafafafafafafafafafaf",
            now + 300,
            now,
        )
        .expect("claim submit");
    assert!(matches!(
        submitted,
        ghost_link_store::FormOptionOutcome::Submit { .. }
    ));
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    rig.dialogue
        .reconcile()
        .await
        .expect("reconcile submitting");
    assert_eq!(
        form_pending(&rig, "frm_submitting").status,
        FormStatus::Cancelled
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, 603).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_SUBMITTING_RECONCILE_NOTICE)
    );
    assert_no_form_backend_calls(&rig);
    rig.dialogue
        .reconcile()
        .await
        .expect("second submitting reconcile");
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .filter(|text| *text == FORM_SUBMITTING_RECONCILE_NOTICE)
            .count(),
        1
    );
}

#[tokio::test]
async fn form_replied_and_cancelled_events_clean_local_state_without_backend_calls() {
    for (event_kind, form_id, expected_status) in [
        ("replied", "frm_event_replied", FormStatus::Settled),
        ("cancelled", "frm_event_cancelled", FormStatus::Cancelled),
    ] {
        let rig = DialogueRig::new().await;
        rig.handle(1, Some("first")).await;
        let session_id = rig.session().expect("session");
        rig.dialogue
            .handle_server_event(&form_created_event(
                form_id,
                &session_id,
                "Event form",
                json!([form_field(
                    "q0",
                    "Pick",
                    None,
                    form_options(&[("Alpha", "Alpha", None)]),
                    true,
                )]),
            ))
            .await
            .expect("form created");
        let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
        let key = form_cancel_key(&keyboard);
        let message_id = form_action_for(&rig, &key).message_id.expect("msg id");
        let event = if event_kind == "replied" {
            form_replied_event(form_id, &session_id)
        } else {
            form_cancelled_event(form_id, &session_id)
        };
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("settlement event");
        assert_no_form_backend_calls(&rig);
        let form = form_pending(&rig, form_id);
        assert_eq!(form.status, expected_status);
        assert!(form.title.is_empty());
        assert!(form.fields.is_empty());
        assert!(form.answers.is_empty());
        assert!(form_action_for(&rig, &key).consumed_at.is_some());
        assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;

        // Duplicate and out-of-band events are safe.
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("duplicate event");
        let wrong_session = form_replied_event(form_id, "ses_other");
        rig.dialogue
            .handle_server_event(&wrong_session)
            .await
            .expect("wrong session event");
        let out_of_band = form_cancelled_event("frm_unknown", &session_id);
        rig.dialogue
            .handle_server_event(&out_of_band)
            .await
            .expect("unknown form event");
        let malformed: ServerEvent = serde_json::from_value(json!({
            "id": "evt_bad_settle",
            "type": "form.replied",
            "data": { "unexpected": "sensitive answer" }
        }))
        .expect("parse malformed");
        rig.dialogue
            .handle_server_event(&malformed)
            .await
            .expect("malformed settlement event");
        assert_no_form_backend_calls(&rig);

        // Stale option/cancel callbacks are unavailable and never call backend.
        let stale_option = accepted_form_option_callback(&key, 0, OWNER_ID, CHAT_ID);
        rig.dialogue
            .handle_callback(&stale_option)
            .await
            .expect("stale option");
        let stale_cancel = accepted_callback(CallbackAction::FormCancel, &key, OWNER_ID, CHAT_ID);
        rig.dialogue
            .handle_callback(&stale_cancel)
            .await
            .expect("stale cancel");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );
        assert_no_form_backend_calls(&rig);
    }
}

#[tokio::test]
async fn next_form_field_delivery_failure_cancels_form_fail_safe() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    let fields = json!([
        form_field(
            "q0",
            "First",
            None,
            form_options(&[("Alpha", "Alpha", None), ("Beta", "Beta", None)]),
            false,
        ),
        form_field(
            "q1",
            "Second",
            None,
            form_options(&[("Gamma", "Gamma", None)]),
            false,
        ),
    ]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_next_fail",
            &session_id,
            "Next failure form",
            fields,
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let first_key = form_cancel_key(&keyboard);
    let first_message = form_action_for(&rig, &first_key)
        .message_id
        .expect("msg id");
    rig.telegram.fail_next_send(500, "next field send failed");
    let callback = accepted_form_option_callback(&first_key, 0, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("option with failed next field");

    let cancels = rig.opencode.form_cancel_requests();
    assert_eq!(cancels.len(), 1);
    assert_eq!(
        cancels[0].path(),
        format!("/api/session/{session_id}/form/frm_next_fail")
    );
    assert_eq!(
        response_query_value(&cancels[0].target, "message").as_deref(),
        Some("Next form question could not be shown in Telegram")
    );
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_FORM_NEXT_FIELD_FAILED_REPLY)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_NEXT_FIELD_FAILED_CANCELLED_NOTICE)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, first_message).await;
    let form = form_pending(&rig, "frm_next_fail");
    assert_eq!(form.status, FormStatus::Cancelled);
    assert!(form.title.is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_form_actions()
            .expect("actions")
            .is_empty()
    );
    assert!(rig.opencode.form_reply_requests().is_empty());
    let successful = rig.telegram.successful_non_marker_messages();
    assert_eq!(
        successful
            .iter()
            .filter(|message| message.get("reply_markup").is_some())
            .count(),
        1,
        "only the initial form keyboard was delivered"
    );
    for message in &successful {
        let text = message["text"].as_str().unwrap_or_default();
        assert!(!text.contains("Question 2 of 2"), "{text}");
    }
}

fn mock_session(id: &str, title: &str, directory: Option<&str>) -> Value {
    let mut session = json!({
        "id": id,
        "title": title,
        "time": { "created": 1, "updated": 2 }
    });
    if let Some(directory) = directory {
        session["location"] = json!({ "directory": directory });
    }
    session
}

fn query_params(target: &str) -> HashMap<String, String> {
    let url = Url::parse(&format!("http://127.0.0.1:1{target}")).expect("parse request target");
    url.query_pairs().into_owned().collect()
}

#[tokio::test]
async fn projects_lists_sorted_trusted_names_and_project_validates_unknown_and_paths() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/projects")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![format!(
            "{PROJECTS_HEADER}\n- ghostlink (current)\n- second"
        )]
    );
    assert!(rig.opencode.requests().is_empty());

    rig.handle(2, Some("/project second")).await;
    assert_eq!(
        lock_store(&rig.store)
            .get_project(CHAT_ID)
            .expect("project"),
        Some(SECOND_PROJECT_NAME.to_owned())
    );
    rig.handle(3, Some("/projects")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[2],
        "Trusted projects:\n- ghostlink\n- second (current)"
    );

    rig.handle(4, Some("/project nope")).await;
    rig.handle(5, Some("/project ../../etc")).await;
    rig.handle(6, Some("/project /etc")).await;
    rig.handle(7, Some("/project ../other")).await;
    rig.handle(8, Some("/project")).await;
    rig.handle(9, Some("/project second extra")).await;
    rig.handle(10, Some("/PROJECT second")).await;
    rig.handle(11, Some("/projects extra")).await;

    let sent = rig.telegram.sent_non_marker_texts();
    assert_eq!(sent[3], PROJECT_UNKNOWN_REPLY);
    assert_eq!(sent[4], PROJECT_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[5], PROJECT_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[6], PROJECT_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[7], PROJECT_USAGE_REPLY);
    assert_eq!(sent[8], PROJECT_USAGE_REPLY);
    assert_eq!(sent[9], UNKNOWN_COMMAND_REPLY);
    assert_eq!(sent[10], UNEXPECTED_ARGUMENTS_REPLY);
    for reply in &sent {
        assert!(!reply.contains("../../etc"), "{reply}");
        assert!(!reply.contains("/etc"), "{reply}");
        assert!(!reply.contains(PROJECT_DIR), "{reply}");
        assert!(!reply.contains(SECOND_PROJECT_DIR), "{reply}");
    }
    assert_eq!(
        lock_store(&rig.store)
            .get_project(CHAT_ID)
            .expect("project"),
        Some(SECOND_PROJECT_NAME.to_owned())
    );
    assert!(rig.opencode.requests().is_empty());
}

#[tokio::test]
async fn project_switch_clears_session_blocks_active_run_and_same_project_is_noop() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/new")).await;
    let first_session = rig.session().expect("session in default project");
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(
        rig.opencode.session_create_requests()[0].json()["location"]["directory"],
        json!(PROJECT_DIR)
    );

    rig.handle(2, Some("/project ghostlink")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[1],
        format!("{PROJECT_ALREADY_SELECTED_PREFIX}{PROJECT_NAME}.")
    );
    assert_eq!(rig.session().as_deref(), Some(first_session.as_str()));
    assert_eq!(rig.opencode.session_create_requests().len(), 1);

    rig.handle(3, Some("/project second")).await;
    let selected_reply = &rig.telegram.sent_non_marker_texts()[2];
    assert!(
        selected_reply.starts_with(&format!("{PROJECT_SELECTED_PREFIX}{SECOND_PROJECT_NAME}")),
        "{selected_reply}"
    );
    assert!(!selected_reply.contains(PROJECT_DIR));
    assert!(!selected_reply.contains(SECOND_PROJECT_DIR));
    assert_eq!(rig.session(), None);
    assert_eq!(
        lock_store(&rig.store)
            .get_project(CHAT_ID)
            .expect("project"),
        Some(SECOND_PROJECT_NAME.to_owned())
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);

    rig.handle(4, Some("/new")).await;
    let second_session = rig.session().expect("session in selected project");
    assert_ne!(second_session, first_session);
    let creates = rig.opencode.session_create_requests();
    assert_eq!(creates.len(), 2);
    assert_eq!(
        creates[1].json()["location"]["directory"],
        json!(SECOND_PROJECT_DIR)
    );

    rig.prepare_active_run(CHAT_ID, &second_session, "msg_project_active");
    rig.handle(5, Some("/project ghostlink")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[4],
        PROJECT_BLOCKED_ACTIVE_RUN_REPLY
    );
    assert_eq!(
        lock_store(&rig.store)
            .get_project(CHAT_ID)
            .expect("project"),
        Some(SECOND_PROJECT_NAME.to_owned())
    );
    assert_eq!(rig.session().as_deref(), Some(second_session.as_str()));
    assert_eq!(rig.opencode.session_create_requests().len(), 2);
}

#[tokio::test]
async fn plain_text_auto_create_and_new_use_selected_trusted_project() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/project second")).await;
    rig.handle(2, Some("hello selected project")).await;

    let creates = rig.opencode.session_create_requests();
    assert_eq!(creates.len(), 1);
    let body = creates[0].json();
    assert_eq!(body["location"]["directory"], json!(SECOND_PROJECT_DIR));
    let session_id = body["id"].as_str().expect("session id");
    assert_eq!(rig.session().as_deref(), Some(session_id));
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].path(),
        format!("/api/session/{session_id}/prompt")
    );
    assert_eq!(
        lock_store(&rig.store)
            .get_project(CHAT_ID)
            .expect("project"),
        Some(SECOND_PROJECT_NAME.to_owned())
    );

    let second = DialogueRig::with_projects(two_projects(), 300).await;
    second.handle(1, Some("/project second")).await;
    second.handle(2, Some("/new")).await;
    let creates = second.opencode.session_create_requests();
    assert_eq!(creates.len(), 1);
    assert_eq!(
        creates[0].json()["location"]["directory"],
        json!(SECOND_PROJECT_DIR)
    );
    assert_eq!(
        lock_store(&second.store)
            .get_project(CHAT_ID)
            .expect("project"),
        Some(SECOND_PROJECT_NAME.to_owned())
    );
}

#[tokio::test]
async fn stale_stored_project_falls_back_to_default_and_is_repaired() {
    let rig = DialogueRig::new().await;
    {
        let store = lock_store(&rig.store);
        store.set_session(CHAT_ID, "ses_stale").expect("session");
        store
            .set_project(CHAT_ID, "removed-project")
            .expect("stale project");
    }

    rig.handle(1, Some("/projects")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec!["Trusted projects:\n- ghostlink (current)".to_owned()]
    );
    {
        let store = lock_store(&rig.store);
        assert_eq!(
            store.get_project(CHAT_ID).expect("repaired project"),
            Some(PROJECT_NAME.to_owned())
        );
        assert_eq!(store.get_session(CHAT_ID).expect("cleared session"), None);
    }
    assert!(rig.opencode.requests().is_empty());

    rig.handle(2, Some("/status")).await;
    assert!(rig.telegram.sent_non_marker_texts()[1].contains("Project: ghostlink"));
    assert!(!rig.telegram.sent_non_marker_texts()[1].contains("removed-project"));
    assert!(!rig.telegram.sent_non_marker_texts()[1].contains(PROJECT_DIR));
}

#[tokio::test]
async fn sessions_lists_filtered_sanitized_current_and_handles_empty_error_and_active_run() {
    let rig = DialogueRig::new().await;
    lock_store(&rig.store)
        .set_session(CHAT_ID, "ses_current")
        .expect("session");
    let long_title = "L".repeat(120);
    rig.opencode.set_sessions(&[
        mock_session("ses_current", "Current\n  Task\tTitle", Some(PROJECT_DIR)),
        mock_session(
            "ses_other",
            "Secret other title",
            Some("/tmp/other-project"),
        ),
        mock_session("ses_long", &long_title, Some(PROJECT_DIR)),
        mock_session("ses_noloc", "No location title", None),
        mock_session("bad/id", "Unsafe id", Some(PROJECT_DIR)),
    ]);

    rig.handle(1, Some("/sessions")).await;
    let replies = rig.telegram.sent_non_marker_texts();
    assert_eq!(replies.len(), 1);
    let reply = &replies[0];
    assert!(
        reply.starts_with(&format!("{SESSIONS_HEADER_PREFIX}{PROJECT_NAME}:")),
        "{reply}"
    );
    assert!(
        reply.contains("- ses_current — Current Task Title (current)"),
        "{reply}"
    );
    assert!(reply.contains("- ses_long — "), "{reply}");
    assert!(reply.contains(&format!("{}…", "L".repeat(80))), "{reply}");
    assert!(!reply.contains(&"L".repeat(81)), "{reply}");
    assert!(reply.contains("- ses_noloc — No location title"), "{reply}");
    assert!(!reply.contains("ses_other"), "{reply}");
    assert!(!reply.contains("Secret other title"), "{reply}");
    assert!(!reply.contains("bad/id"), "{reply}");
    assert!(!reply.contains(PROJECT_DIR), "{reply}");
    assert!(!reply.contains("/tmp/other-project"), "{reply}");

    let requests = rig.opencode.session_list_requests();
    assert_eq!(requests.len(), 1);
    let params = query_params(&requests[0].target);
    assert_eq!(
        params.get("directory").map(String::as_str),
        Some(PROJECT_DIR)
    );
    assert_eq!(params.get("limit").map(String::as_str), Some("10"));
    assert_eq!(params.get("order").map(String::as_str), Some("desc"));
    assert_eq!(params.get("parentID").map(String::as_str), Some("null"));
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());

    // Read-only listing still works while the current session has an active run.
    rig.prepare_active_run(CHAT_ID, "ses_current", "msg_active_list");
    rig.handle(2, Some("/sessions")).await;
    assert_eq!(rig.opencode.session_list_requests().len(), 2);
    assert!(rig.telegram.sent_non_marker_texts()[1].starts_with(SESSIONS_HEADER_PREFIX));

    rig.opencode.fail_session_list(503);
    rig.handle(3, Some("/sessions")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[2],
        SESSIONS_ERROR_REPLY
    );

    rig.opencode.allow_session_list();
    rig.opencode.set_sessions(&[]);
    rig.handle(4, Some("/sessions")).await;
    let empty_reply = &rig.telegram.sent_non_marker_texts()[3];
    assert!(
        empty_reply.starts_with(&format!("{NO_SESSIONS_PREFIX}{PROJECT_NAME}")),
        "{empty_reply}"
    );
    assert!(empty_reply.contains("/new"), "{empty_reply}");
}

#[tokio::test]
async fn resume_verifies_project_idle_and_sets_session_with_safe_errors() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.opencode.set_sessions(&[
        mock_session("ses_good", "Good\n  Title", Some(PROJECT_DIR)),
        mock_session("ses_other", "Other", Some("/tmp/other-project")),
        mock_session("ses_noloc", "No location", None),
        mock_session("ses_busy", "Busy", Some(PROJECT_DIR)),
    ]);

    rig.handle(1, Some("/resume ses_good")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[0];
    assert!(
        reply.starts_with(&format!("{RESUMED_SESSION_PREFIX}ses_good")),
        "{reply}"
    );
    assert!(reply.contains("Good Title"), "{reply}");
    assert!(!reply.contains(PROJECT_DIR), "{reply}");
    assert_eq!(rig.session().as_deref(), Some("ses_good"));
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/ses_good")
            .len(),
        1
    );
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/active")
            .len(),
        1
    );
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());

    rig.handle(2, Some("/resume ses_other")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[1],
        RESUME_WRONG_PROJECT_REPLY
    );
    rig.handle(3, Some("/resume ses_noloc")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[2],
        RESUME_WRONG_PROJECT_REPLY
    );
    rig.handle(4, Some("/resume ses_missing")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[3],
        RESUME_SESSION_NOT_FOUND_REPLY
    );
    assert_eq!(rig.session().as_deref(), Some("ses_good"));

    rig.opencode.set_active_sessions(&["ses_busy"]);
    rig.handle(5, Some("/resume ses_busy")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[4],
        RESUME_SESSION_ACTIVE_REPLY
    );
    assert_eq!(rig.session().as_deref(), Some("ses_good"));
    rig.opencode.set_active_sessions(&[]);

    rig.opencode.fail_session_get(500);
    rig.handle(6, Some("/resume ses_good")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[5],
        RESUME_SESSION_FAILED_REPLY
    );
    rig.opencode.allow_session_get();

    rig.handle(7, Some("/resume bad/id")).await;
    rig.handle(8, Some("/resume ../etc")).await;
    rig.handle(9, Some("/resume")).await;
    rig.handle(10, Some("/resume a b")).await;
    let sent = rig.telegram.sent_non_marker_texts();
    assert_eq!(sent[6], RESUME_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[7], RESUME_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[8], RESUME_USAGE_REPLY);
    assert_eq!(sent[9], RESUME_USAGE_REPLY);
    for reply in &sent {
        assert!(!reply.contains("../etc"), "{reply}");
        assert!(!reply.contains("/tmp/other-project"), "{reply}");
    }

    rig.opencode.set_active_error(503);
    rig.handle(11, Some("/resume ses_good")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[10],
        RESUME_ACTIVE_CHECK_FAILED_REPLY
    );
    assert_eq!(rig.session().as_deref(), Some("ses_good"));

    let run = rig.prepare_active_run(CHAT_ID, "ses_good", "msg_resume_active");
    let get_requests_before = rig.opencode.session_get_requests().len();
    rig.handle(12, Some("/resume ses_good")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[11],
        RESUME_BLOCKED_ACTIVE_RUN_REPLY
    );
    assert_eq!(
        rig.opencode.session_get_requests().len(),
        get_requests_before
    );
    lock_store(&rig.store)
        .transition_run(run.id, RunStatus::Done, MESSAGE_DATE + 1)
        .expect("finish run");
}

#[tokio::test]
async fn status_shows_project_session_pending_counts_without_paths_or_contents() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/project second")).await;
    rig.handle(2, Some("/new")).await;
    let session_id = rig.session().expect("session in selected project");

    {
        let store = lock_store(&rig.store);
        store
            .create_pending_action(&NewPendingAction {
                attachments: Vec::new(),
                key: "ababababababababababababababab01".to_owned(),
                kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
                chat_id: CHAT_ID,
                from_id: OWNER_ID,
                session_id: Some(session_id.clone()),
                prompt_text: String::new(),
                message_id: Some(10),
                permission: Some(PendingPermission {
                    request_id: "per_status".to_owned(),
                    action: "shell".to_owned(),
                    resources: vec!["sensitive command".to_owned()],
                    save: vec!["sensitive *".to_owned()],
                }),
                form_id: None,
                created_at: 100,
                expires_at: 9_999_999_999,
            })
            .expect("pending permission");
        store
            .create_pending_form(&NewPendingForm {
                form_id: "frm_status".to_owned(),
                session_id: session_id.clone(),
                chat_id: CHAT_ID,
                from_id: OWNER_ID,
                title: "Sensitive form title".to_owned(),
                fields: vec![PendingFormField {
                    key: "q0".to_owned(),
                    title: "Question".to_owned(),
                    description: None,
                    kind: "string".to_owned(),
                    options: Vec::new(),
                    custom: true,
                }],
                created_at: 100,
                expires_at: 9_999_999_999,
            })
            .expect("pending form");
    }
    rig.prepare_active_run(CHAT_ID, &session_id, "msg_status_active");

    rig.handle(3, Some("/status")).await;
    let expected = status_text_for_mode(
        "pult",
        "active",
        "OpenCode: connected (version 2.7.0)",
        SECOND_PROJECT_NAME,
        &session_id,
        "none",
        "running",
        1,
        1,
    );
    assert_eq!(rig.telegram.sent_non_marker_texts()[2], expected);
    let reply = &rig.telegram.sent_non_marker_texts()[2];
    assert!(!reply.contains(SECOND_PROJECT_DIR), "{reply}");
    assert!(!reply.contains(PROJECT_DIR), "{reply}");
    assert!(!reply.contains("sensitive"), "{reply}");
    assert!(!reply.contains("Sensitive form title"), "{reply}");
}

#[tokio::test]
async fn malformed_unknown_and_extra_argument_commands_are_rejected_without_prompt_or_backend() {
    let rig = DialogueRig::new().await;
    let cases = [
        ("/unknown", UNKNOWN_COMMAND_REPLY),
        ("/START", UNKNOWN_COMMAND_REPLY),
        ("/start extra", UNEXPECTED_ARGUMENTS_REPLY),
        ("/help me", UNEXPECTED_ARGUMENTS_REPLY),
        ("/new now", UNEXPECTED_ARGUMENTS_REPLY),
        ("/status all", UNEXPECTED_ARGUMENTS_REPLY),
        ("/cancel now", UNEXPECTED_ARGUMENTS_REPLY),
        ("/stop now", UNEXPECTED_ARGUMENTS_REPLY),
        ("/projects extra", UNEXPECTED_ARGUMENTS_REPLY),
        ("/sessions extra", UNEXPECTED_ARGUMENTS_REPLY),
        ("/models extra", UNEXPECTED_ARGUMENTS_REPLY),
        ("/project", PROJECT_USAGE_REPLY),
        ("/project a b", PROJECT_USAGE_REPLY),
        ("/project /etc", PROJECT_INVALID_ARGUMENT_REPLY),
        ("/resume", RESUME_USAGE_REPLY),
        ("/resume ses_a ses_b", RESUME_USAGE_REPLY),
        ("/resume ../etc", RESUME_INVALID_ARGUMENT_REPLY),
        ("/model", MODEL_USAGE_REPLY),
        ("/model a b", MODEL_USAGE_REPLY),
        ("/model provider", MODEL_INVALID_ARGUMENT_REPLY),
        ("/model ../etc", MODEL_INVALID_ARGUMENT_REPLY),
        ("/model /etc/passwd", MODEL_INVALID_ARGUMENT_REPLY),
        (
            "/model http://example.com/model",
            MODEL_INVALID_ARGUMENT_REPLY,
        ),
        ("/model provider/../secret", MODEL_INVALID_ARGUMENT_REPLY),
        ("/model provider/model?x=1", MODEL_INVALID_ARGUMENT_REPLY),
        ("/model provider/model#", MODEL_INVALID_ARGUMENT_REPLY),
        ("/model provider/model#a#b", MODEL_INVALID_ARGUMENT_REPLY),
        ("/model provider/#model", MODEL_INVALID_ARGUMENT_REPLY),
        ("/variant", VARIANT_USAGE_REPLY),
        ("/variant low high", VARIANT_USAGE_REPLY),
        ("/variant ../etc", VARIANT_INVALID_ARGUMENT_REPLY),
        ("/variant high/bad", VARIANT_INVALID_ARGUMENT_REPLY),
        ("/variant high!", VARIANT_INVALID_ARGUMENT_REPLY),
    ];
    for (index, (text, expected)) in cases.into_iter().enumerate() {
        rig.handle(index as i64 + 1, Some(text)).await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts()[index],
            expected,
            "unexpected reply for {text:?}"
        );
    }
    for reply in rig.telegram.sent_non_marker_texts() {
        for raw in [
            "../etc",
            "/etc/passwd",
            "http://",
            "secret",
            "?x=1",
            PROJECT_DIR,
        ] {
            assert!(!reply.contains(raw), "raw argument leaked: {reply}");
        }
    }
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
}

#[tokio::test]
async fn empty_trusted_project_map_replies_safely_without_paths_or_backend_mutation() {
    let rig = DialogueRig::with_projects(BTreeMap::new(), 300).await;
    for (index, command) in [
        "/projects",
        "/project ghostlink",
        "/sessions",
        "/resume ses_x",
        "/models",
        "/model mockmock/mock-model",
        "/variant high",
    ]
    .into_iter()
    .enumerate()
    {
        rig.handle(index as i64 + 1, Some(command)).await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts()[index],
            NO_PROJECTS_REPLY,
            "unexpected reply for {command}"
        );
    }
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(rig.opencode.session_list_requests().is_empty());
    assert!(rig.opencode.session_get_requests().is_empty());
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.session_model_requests().is_empty());
}

fn mock_model(
    provider: &str,
    model_id: &str,
    catalog_id: &str,
    name: Option<&str>,
    enabled: Option<bool>,
) -> Value {
    let mut model = json!({
        "id": catalog_id,
        "modelID": model_id,
        "providerID": provider,
    });
    if let Some(name) = name {
        model["name"] = json!(name);
    }
    if let Some(enabled) = enabled {
        model["enabled"] = json!(enabled);
    }
    model
}

fn mock_model_with_variants(
    provider: &str,
    model_id: &str,
    catalog_id: &str,
    name: Option<&str>,
    enabled: Option<bool>,
    variants: &[&str],
) -> Value {
    let mut model = mock_model(provider, model_id, catalog_id, name, enabled);
    model["variants"] = Value::Array(
        variants
            .iter()
            .map(|id| json!({ "id": id, "settings": { "ignored": true } }))
            .collect(),
    );
    model
}

#[tokio::test]
async fn models_lists_enabled_sorted_sanitized_models_with_current_marker_and_active_run() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "mock-model", "providerID": "mockmock" }
    }));
    let long_name = format!("  Long\nName {}  ", "N".repeat(MODEL_NAME_MAX_CHARS + 10));
    rig.opencode.set_models(&[
        mock_model(
            "mockmock",
            "mock-model",
            "mockmock/mock-model",
            Some("Mock\n\tModel"),
            Some(true),
        ),
        mock_model(
            "other",
            "disabled-model",
            "other/disabled-model",
            Some("Hidden disabled model"),
            Some(false),
        ),
        mock_model(
            "alpha",
            "alpha-2",
            "alpha/alpha-2",
            Some("Alpha Two"),
            Some(true),
        ),
        mock_model("alpha", "alpha-1", "alpha/alpha-1", None, None),
        mock_model(
            "alpha",
            "alpha-1",
            "alpha/alpha-0",
            Some("Duplicate ignored"),
            Some(true),
        ),
        mock_model("zeta", "long", "zeta/long", Some(&long_name), Some(true)),
    ]);

    rig.handle(2, Some("/models")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[1];
    let expected = format!(
        "{MODELS_HEADER_PREFIX}{PROJECT_NAME}:\n- alpha/alpha-1 — Duplicate ignored\n- alpha/alpha-2 — Alpha Two\n- mockmock/mock-model — Mock Model (current)\n- zeta/long — Long Name {}…",
        "N".repeat(MODEL_NAME_MAX_CHARS - "Long Name ".len())
    );
    assert_eq!(reply, &expected);
    assert!(!reply.contains("disabled-model"), "{reply}");
    assert!(!reply.contains("Hidden disabled model"), "{reply}");
    assert!(!reply.contains(PROJECT_DIR), "{reply}");
    assert!(
        !reply.contains(&"N".repeat(MODEL_NAME_MAX_CHARS + 1)),
        "{reply}"
    );
    let model_requests = rig.opencode.model_list_requests();
    assert_eq!(model_requests.len(), 1);
    let params = query_params(&model_requests[0].target);
    assert_eq!(
        params.get("location[directory]").map(String::as_str),
        Some(PROJECT_DIR)
    );
    assert_eq!(params.get("types").map(String::as_str), Some("chat"));
    assert_eq!(rig.opencode.session_get_requests().len(), 1);
    assert!(rig.opencode.session_model_requests().is_empty());
    assert_eq!(rig.opencode.session_create_requests().len(), 1);

    // Read-only listing still works during an active run.
    let run = rig.prepare_active_run(CHAT_ID, &session_id, "msg_models_active");
    rig.handle(3, Some("/models")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[2], expected);
    assert_eq!(rig.opencode.model_list_requests().len(), 2);
    assert!(rig.opencode.session_model_requests().is_empty());
    assert_eq!(rig.active_run(&session_id).map(|run| run.id), Some(run.id));

    // A failed current-model lookup still lists the catalog without a marker.
    rig.opencode.fail_session_get(500);
    rig.handle(4, Some("/models")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[3];
    assert!(reply.starts_with(&format!("{MODELS_HEADER_PREFIX}{PROJECT_NAME}:\n")));
    assert!(reply.contains("- mockmock/mock-model — Mock Model\n"));
    assert!(!reply.contains("(current)"), "{reply}");
    assert_eq!(rig.opencode.model_list_requests().len(), 3);
    rig.opencode.allow_session_get();

    lock_store(&rig.store)
        .transition_run(run.id, RunStatus::Done, MESSAGE_DATE + 1)
        .expect("finish active run");
    rig.handle(5, Some("/project second")).await;
    rig.handle(6, Some("/models")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[5];
    assert!(reply.starts_with(&format!("{MODELS_HEADER_PREFIX}{SECOND_PROJECT_NAME}:\n")));
    assert!(reply.contains("- mockmock/mock-model — Mock Model\n"));
    assert!(!reply.contains("(current)"), "{reply}");
    assert!(!reply.contains(PROJECT_DIR), "{reply}");
    assert!(!reply.contains(SECOND_PROJECT_DIR), "{reply}");
    let params = query_params(&rig.opencode.model_list_requests()[3].target);
    assert_eq!(
        params.get("location[directory]").map(String::as_str),
        Some(SECOND_PROJECT_DIR)
    );
    assert_eq!(params.get("types").map(String::as_str), Some("chat"));
}

#[tokio::test]
async fn models_handles_empty_disabled_error_and_caps_large_catalogs() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR }
    }));

    rig.opencode.set_models(&[]);
    rig.handle(2, Some("/models")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[1],
        format!("{NO_MODELS_PREFIX}{PROJECT_NAME}.")
    );
    assert_eq!(
        rig.opencode.session_get_requests().len(),
        0,
        "empty catalog does not need a marker lookup"
    );

    rig.opencode.set_models(&[
        mock_model("p", "m1", "p/m1", Some("One"), Some(false)),
        mock_model("p", "m2", "p/m2", Some("Two"), Some(false)),
    ]);
    rig.handle(3, Some("/models")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[2],
        format!("{NO_MODELS_PREFIX}{PROJECT_NAME}.")
    );
    assert_eq!(rig.opencode.session_get_requests().len(), 0);

    rig.opencode.fail_model_list(503);
    rig.handle(4, Some("/models")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[3], MODELS_ERROR_REPLY);
    rig.opencode.allow_model_list();
    assert_eq!(rig.opencode.model_list_requests().len(), 3);

    let models: Vec<Value> = (0..45)
        .map(|index| {
            let id = format!("model-{index:02}");
            mock_model(
                "provider",
                &id,
                &format!("provider/{id}"),
                Some(&format!("Model {index:02}")),
                Some(true),
            )
        })
        .collect();
    rig.opencode.set_models(&models);
    rig.handle(5, Some("/models")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[4];
    let lines: Vec<&str> = reply.lines().collect();
    assert_eq!(lines.len(), 1 + MODEL_LIST_LIMIT + 1, "{reply}");
    assert_eq!(lines[0], format!("{MODELS_HEADER_PREFIX}{PROJECT_NAME}:"));
    assert_eq!(lines[1], "- provider/model-00 — Model 00");
    assert_eq!(
        lines[MODEL_LIST_LIMIT],
        format!(
            "- provider/model-{} — Model {}",
            MODEL_LIST_LIMIT - 1,
            MODEL_LIST_LIMIT - 1
        )
    );
    let footer = lines[MODEL_LIST_LIMIT + 1];
    assert!(
        footer.contains(&format!("{} more models", 45 - MODEL_LIST_LIMIT)),
        "{footer}"
    );
    assert!(
        footer.contains(&format!("showing first {MODEL_LIST_LIMIT} of 45")),
        "{footer}"
    );
    assert!(footer.contains("/model <provider/model>"), "{footer}");
    assert!(!reply.contains("model-30"), "{reply}");
    assert!(!reply.contains("model-44"), "{reply}");
}

#[tokio::test]
async fn model_selects_exact_enabled_catalog_model_for_current_session() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    rig.opencode.set_models(&[
        mock_model(
            "mockmock",
            "mock-model",
            "mockmock/mock-model",
            Some("Mock Model"),
            Some(true),
        ),
        mock_model(
            "openrouter",
            "anthropic/claude-3.5",
            "openrouter/anthropic/claude-3.5",
            Some("Claude"),
            Some(true),
        ),
        mock_model(
            "mockmock",
            "disabled",
            "mockmock/disabled",
            Some("Disabled"),
            Some(false),
        ),
    ]);

    rig.handle(2, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[1],
        format!("{MODEL_SELECTED_PREFIX}mockmock/mock-model.")
    );
    let model_requests = rig.opencode.session_model_requests();
    assert_eq!(model_requests.len(), 1);
    assert_eq!(
        model_requests[0].path(),
        format!("/api/session/{session_id}/model")
    );
    assert_eq!(
        model_requests[0].json(),
        json!({ "model": { "id": "mock-model", "providerID": "mockmock" } })
    );
    let params = query_params(&rig.opencode.model_list_requests()[0].target);
    assert_eq!(
        params.get("location[directory]").map(String::as_str),
        Some(PROJECT_DIR)
    );
    assert_eq!(params.get("types").map(String::as_str), Some("chat"));
    assert_eq!(rig.opencode.session_get_requests().len(), 1);
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));

    rig.handle(3, Some("/model openrouter/anthropic/claude-3.5"))
        .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[2],
        format!("{MODEL_SELECTED_PREFIX}openrouter/anthropic/claude-3.5.")
    );
    assert_eq!(
        rig.opencode.session_model_requests()[1].json(),
        json!({ "model": { "id": "anthropic/claude-3.5", "providerID": "openrouter" } })
    );
    assert_eq!(rig.opencode.session_get_requests().len(), 2);
    assert_eq!(rig.opencode.model_list_requests().len(), 2);

    let posts_before = rig.opencode.session_model_requests().len();
    for command in [
        "/model mockmock/disabled",
        "/model mockmock/missing",
        "/model MOCKMOCK/mock-model",
        "/model mockmock/mock-model/extra",
    ] {
        rig.handle(4, Some(command)).await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts().last().expect("reply"),
            MODEL_UNKNOWN_REPLY,
            "unexpected reply for {command}"
        );
    }
    assert_eq!(rig.opencode.session_model_requests().len(), posts_before);
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));

    rig.handle(5, Some("/status")).await;
    let sent = rig.telegram.sent_non_marker_texts();
    let status = sent.last().expect("status reply");
    assert!(
        status.contains("Model: openrouter/anthropic/claude-3.5\n"),
        "{status}"
    );
    assert!(!status.contains(PROJECT_DIR), "{status}");

    // /models marks the model selected in OpenCode as current.
    rig.handle(6, Some("/models")).await;
    let sent = rig.telegram.sent_non_marker_texts();
    let listed = sent.last().expect("models reply");
    assert!(
        listed.contains("- openrouter/anthropic/claude-3.5 — Claude (current)"),
        "{listed}"
    );
}

#[tokio::test]
async fn model_blocks_and_fails_closed_without_backend_mutation() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.opencode.set_models(&[mock_model(
        "mockmock",
        "mock-model",
        "mockmock/mock-model",
        Some("Mock Model"),
        Some(true),
    )]);

    // No current session: no implicit creation and no backend calls.
    rig.handle(1, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[0],
        MODEL_NO_SESSION_REPLY
    );
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(rig.session(), None);

    rig.handle(2, Some("/model /etc/passwd")).await;
    rig.handle(3, Some("/model")).await;
    rig.handle(4, Some("/model a b")).await;
    rig.handle(5, Some("/model http://example.com/model")).await;
    rig.handle(6, Some("/model provider/../secret")).await;
    let sent = rig.telegram.sent_non_marker_texts();
    assert_eq!(sent[1], MODEL_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[2], MODEL_USAGE_REPLY);
    assert_eq!(sent[3], MODEL_USAGE_REPLY);
    assert_eq!(sent[4], MODEL_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[5], MODEL_INVALID_ARGUMENT_REPLY);
    assert!(rig.opencode.requests().is_empty());
    for reply in &sent {
        assert!(!reply.contains("/etc/passwd"), "{reply}");
        assert!(!reply.contains("http://"), "{reply}");
        assert!(!reply.contains("../secret"), "{reply}");
    }

    rig.handle(7, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    assert_eq!(rig.opencode.session_create_requests().len(), 1);

    // Session in another project: fail closed before listing or posting.
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": "/tmp/other-project" }
    }));
    rig.handle(8, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_WRONG_PROJECT_REPLY
    );
    // Missing location also fails closed.
    rig.opencode.put_session(json!({ "id": session_id }));
    rig.handle(9, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_WRONG_PROJECT_REPLY
    );
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.session_model_requests().is_empty());
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));

    // Session not found in OpenCode.
    rig.opencode.set_sessions(&[]);
    rig.handle(10, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_SESSION_NOT_FOUND_REPLY
    );
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.session_model_requests().is_empty());

    // Session lookup API error.
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR }
    }));
    rig.opencode.fail_session_get(500);
    rig.handle(11, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_SESSION_FAILED_REPLY
    );
    rig.opencode.allow_session_get();
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.session_model_requests().is_empty());

    // Catalog lookup API error.
    rig.opencode.fail_model_list(503);
    rig.handle(12, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODELS_ERROR_REPLY
    );
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert!(rig.opencode.session_model_requests().is_empty());
    rig.opencode.allow_model_list();

    // Model update API error: single POST, no retry, mapping unchanged.
    rig.opencode.fail_session_model(500);
    rig.handle(13, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_SET_FAILED_REPLY
    );
    assert_eq!(rig.opencode.session_model_requests().len(), 1);
    assert_eq!(rig.opencode.model_list_requests().len(), 2);
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
    rig.opencode.allow_session_model();

    // Active run blocks before any backend call.
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR }
    }));
    let gets_before = rig.opencode.session_get_requests().len();
    let lists_before = rig.opencode.model_list_requests().len();
    let posts_before = rig.opencode.session_model_requests().len();
    rig.prepare_active_run(CHAT_ID, &session_id, "msg_model_active");
    rig.handle(14, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_BLOCKED_ACTIVE_RUN_REPLY
    );
    assert_eq!(rig.opencode.session_get_requests().len(), gets_before);
    assert_eq!(rig.opencode.model_list_requests().len(), lists_before);
    assert_eq!(rig.opencode.session_model_requests().len(), posts_before);
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
}

#[tokio::test]
async fn variant_selects_advertised_variant_and_default_resets_current_session_model() {
    let capture = LogCapture::start();
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "mock-model", "providerID": "mockmock", "variant": "low" }
    }));
    rig.opencode.set_models(&[mock_model_with_variants(
        "mockmock",
        "mock-model",
        "mockmock/mock-model",
        Some("Mock Model"),
        Some(true),
        &["low", "high", "secret-variant"],
    )]);

    rig.handle(2, Some("/variant secret-variant")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[1],
        format!("{VARIANT_SELECTED_PREFIX}mockmock/mock-model#secret-variant.")
    );
    let posts = rig.opencode.session_model_requests();
    assert_eq!(posts.len(), 1);
    assert_eq!(posts[0].path(), format!("/api/session/{session_id}/model"));
    assert_eq!(
        posts[0].json(),
        json!({
            "model": {
                "id": "mock-model",
                "providerID": "mockmock",
                "variant": "secret-variant"
            }
        })
    );
    assert_eq!(rig.opencode.session_get_requests().len(), 1);
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));

    rig.handle(3, Some("/status")).await;
    let status = &rig.telegram.sent_non_marker_texts()[2];
    assert!(
        status.contains(&format!(
            "Session: {session_id}\nModel: mockmock/mock-model#secret-variant\n"
        )),
        "{status}"
    );

    rig.handle(4, Some("/variant default")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[3],
        format!("{VARIANT_SELECTED_PREFIX}mockmock/mock-model#default.")
    );
    let posts = rig.opencode.session_model_requests();
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[1].json(),
        json!({ "model": { "id": "mock-model", "providerID": "mockmock" } })
    );
    assert!(posts[1].json()["model"].get("variant").is_none());
    assert_eq!(rig.opencode.session_get_requests().len(), 3);
    assert_eq!(rig.opencode.model_list_requests().len(), 2);
    assert!(rig.opencode.prompt_requests().is_empty());

    // OpenCode reporting an explicit `default` variant renders #default.
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "mock-model", "providerID": "mockmock", "variant": "default" }
    }));
    rig.handle(5, Some("/status")).await;
    let status = &rig.telegram.sent_non_marker_texts()[4];
    assert!(
        status.contains("Model: mockmock/mock-model#default\n"),
        "{status}"
    );
    let logs = capture.contents();
    assert!(
        logs.contains("model variant selected for current session"),
        "{logs}"
    );
    assert!(!logs.contains("secret-variant"), "{logs}");
    assert!(!logs.contains("mock-model"), "{logs}");
}

#[tokio::test]
async fn model_with_optional_variant_validates_catalog_and_reports_selection() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR }
    }));
    rig.opencode.set_models(&[
        mock_model_with_variants(
            "mockmock",
            "mock-model",
            "mockmock/mock-model",
            Some("Mock Model"),
            Some(true),
            &["low", "high", "max"],
        ),
        mock_model(
            "mockmock",
            "plain",
            "mockmock/plain",
            Some("Plain"),
            Some(true),
        ),
    ]);

    rig.handle(2, Some("/model mockmock/mock-model")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[1],
        format!("{MODEL_SELECTED_PREFIX}mockmock/mock-model.")
    );
    assert_eq!(
        rig.opencode.session_model_requests()[0].json(),
        json!({ "model": { "id": "mock-model", "providerID": "mockmock" } })
    );

    rig.handle(3, Some("/model mockmock/mock-model#max")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[2],
        format!("{MODEL_SELECTED_PREFIX}mockmock/mock-model#max.")
    );
    let posts = rig.opencode.session_model_requests();
    assert_eq!(posts.len(), 2);
    assert_eq!(
        posts[1].json(),
        json!({ "model": { "id": "mock-model", "providerID": "mockmock", "variant": "max" } })
    );

    rig.handle(4, Some("/status")).await;
    assert!(
        rig.telegram.sent_non_marker_texts()[3].contains("Model: mockmock/mock-model#max\n"),
        "{}",
        rig.telegram.sent_non_marker_texts()[3]
    );

    rig.handle(5, Some("/model mockmock/mock-model#default"))
        .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[4],
        format!("{MODEL_SELECTED_PREFIX}mockmock/mock-model#default.")
    );
    let posts = rig.opencode.session_model_requests();
    assert_eq!(posts.len(), 3);
    assert_eq!(
        posts[2].json(),
        json!({ "model": { "id": "mock-model", "providerID": "mockmock" } })
    );
    assert!(posts[2].json()["model"].get("variant").is_none());

    rig.handle(6, Some("/model mockmock/mock-model#medium"))
        .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[5],
        format!("{VARIANT_UNKNOWN_PREFIX}high, low, max{VARIANT_UNKNOWN_SUFFIX}")
    );
    assert_eq!(rig.opencode.session_model_requests().len(), 3);

    rig.handle(7, Some("/model mockmock/plain#high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[6],
        VARIANT_NONE_AVAILABLE_REPLY
    );
    assert_eq!(rig.opencode.session_model_requests().len(), 3);

    rig.handle(8, Some("/model mockmock/plain#default")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[7],
        format!("{MODEL_SELECTED_PREFIX}mockmock/plain#default.")
    );
    let posts = rig.opencode.session_model_requests();
    assert_eq!(posts.len(), 4);
    assert_eq!(
        posts[3].json(),
        json!({ "model": { "id": "plain", "providerID": "mockmock" } })
    );
    assert!(rig.opencode.prompt_requests().is_empty());
}

#[tokio::test]
async fn variant_rejects_unadvertised_unknown_and_missing_catalog_models_safely() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    let selected_session = |model: Value| {
        json!({
            "id": session_id,
            "location": { "directory": PROJECT_DIR },
            "model": model
        })
    };
    rig.opencode.put_session(selected_session(json!({
        "id": "mock-model",
        "providerID": "mockmock"
    })));
    rig.opencode.set_models(&[
        json!({
            "id": "mockmock/mock-model",
            "modelID": "mock-model",
            "providerID": "mockmock",
            "enabled": true,
            "variants": [
                { "id": "high", "settings": { "x": 1 } },
                { "id": "low" },
                { "id": "high" },
                { "id": "bad id" },
                { "id": "../etc" },
                { "id": 7 },
                { "settings": {} },
                "high"
            ]
        }),
        mock_model(
            "mockmock",
            "plain",
            "mockmock/plain",
            Some("Plain"),
            Some(true),
        ),
        mock_model_with_variants(
            "mockmock",
            "disabled-model",
            "mockmock/disabled-model",
            Some("Disabled"),
            Some(false),
            &["high"],
        ),
    ]);

    let expected_available = format!("{VARIANT_UNKNOWN_PREFIX}high, low{VARIANT_UNKNOWN_SUFFIX}");
    rig.handle(2, Some("/variant max")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[1], expected_available);
    rig.handle(3, Some("/variant HIGH")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[2], expected_available);
    assert_eq!(rig.opencode.model_list_requests().len(), 2);
    assert!(rig.opencode.session_model_requests().is_empty());

    rig.opencode.put_session(selected_session(json!({
        "id": "plain",
        "providerID": "mockmock"
    })));
    rig.handle(4, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[3],
        VARIANT_NONE_AVAILABLE_REPLY
    );
    assert!(rig.opencode.session_model_requests().is_empty());
    rig.handle(5, Some("/variant default")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[4],
        format!("{VARIANT_SELECTED_PREFIX}mockmock/plain#default.")
    );
    assert_eq!(
        rig.opencode.session_model_requests()[0].json(),
        json!({ "model": { "id": "plain", "providerID": "mockmock" } })
    );

    rig.opencode.put_session(selected_session(json!({
        "id": "missing",
        "providerID": "mockmock"
    })));
    rig.handle(6, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[5],
        VARIANT_MODEL_UNAVAILABLE_REPLY
    );
    rig.opencode.put_session(selected_session(json!({
        "id": "disabled-model",
        "providerID": "mockmock"
    })));
    rig.handle(7, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[6],
        VARIANT_MODEL_UNAVAILABLE_REPLY
    );
    assert_eq!(rig.opencode.session_model_requests().len(), 1);

    let lists_before = rig.opencode.model_list_requests().len();
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR }
    }));
    rig.handle(8, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[7],
        VARIANT_NO_MODEL_REPLY
    );
    for (offset, model) in [
        json!({ "id": "bad model", "providerID": "mockmock" }),
        json!({ "id": "mock-model", "providerID": "bad provider" }),
        json!({
            "id": "mock-model",
            "providerID": "mockmock",
            "variant": "bad variant"
        }),
    ]
    .into_iter()
    .enumerate()
    {
        rig.opencode.put_session(selected_session(model));
        rig.handle(9 + offset as i64, Some("/variant high")).await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts().last().expect("reply"),
            VARIANT_NO_MODEL_REPLY
        );
    }
    assert_eq!(rig.opencode.model_list_requests().len(), lists_before);
    assert_eq!(rig.opencode.session_model_requests().len(), 1);

    let many: Vec<Value> = (0..20)
        .rev()
        .map(|index| json!({ "id": format!("variant-{index:02}") }))
        .collect();
    rig.opencode.set_models(&[json!({
        "id": "mockmock/mock-model",
        "modelID": "mock-model",
        "providerID": "mockmock",
        "enabled": true,
        "variants": many
    })]);
    rig.opencode.put_session(selected_session(json!({
        "id": "mock-model",
        "providerID": "mockmock"
    })));
    rig.handle(20, Some("/variant nope")).await;
    let reply = rig
        .telegram
        .sent_non_marker_texts()
        .last()
        .cloned()
        .expect("reply");
    assert!(reply.starts_with(VARIANT_UNKNOWN_PREFIX), "{reply}");
    assert!(reply.ends_with(VARIANT_UNKNOWN_SUFFIX), "{reply}");
    let listed = reply
        .strip_prefix(VARIANT_UNKNOWN_PREFIX)
        .expect("prefix")
        .strip_suffix(VARIANT_UNKNOWN_SUFFIX)
        .expect("suffix");
    assert_eq!(
        listed,
        "variant-00, variant-01, variant-02, variant-03, variant-04, variant-05, variant-06, variant-07, variant-08, variant-09, variant-10, variant-11, variant-12, variant-13, variant-14, variant-15, … (+4 more)"
    );
    assert_eq!(MODEL_VARIANT_LIST_LIMIT, 16);
    assert!(!listed.contains("variant-16"));
    assert_eq!(rig.opencode.session_model_requests().len(), 1);
}

#[tokio::test]
async fn variant_blocks_and_fails_closed_without_backend_mutation() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.opencode.set_models(&[mock_model_with_variants(
        "mockmock",
        "mock-model",
        "mockmock/mock-model",
        Some("Mock Model"),
        Some(true),
        &["low", "high"],
    )]);

    rig.handle(1, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[0],
        MODEL_NO_SESSION_REPLY
    );
    assert!(rig.opencode.requests().is_empty());

    rig.handle(2, Some("/variant")).await;
    rig.handle(3, Some("/variant a b")).await;
    rig.handle(4, Some("/variant ../etc")).await;
    rig.handle(5, Some("/variant high!")).await;
    let sent = rig.telegram.sent_non_marker_texts();
    assert_eq!(sent[1], VARIANT_USAGE_REPLY);
    assert_eq!(sent[2], VARIANT_USAGE_REPLY);
    assert_eq!(sent[3], VARIANT_INVALID_ARGUMENT_REPLY);
    assert_eq!(sent[4], VARIANT_INVALID_ARGUMENT_REPLY);
    assert!(rig.opencode.requests().is_empty());

    rig.handle(6, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    let session_with = |location: Option<&str>| {
        let mut session = json!({
            "id": session_id,
            "model": { "id": "mock-model", "providerID": "mockmock" }
        });
        if let Some(location) = location {
            session["location"] = json!({ "directory": location });
        }
        session
    };

    rig.opencode
        .put_session(session_with(Some("/tmp/other-project")));
    rig.handle(7, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_WRONG_PROJECT_REPLY
    );
    rig.opencode.put_session(session_with(None));
    rig.handle(8, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_WRONG_PROJECT_REPLY
    );
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.session_model_requests().is_empty());

    rig.opencode.put_session(session_with(Some(PROJECT_DIR)));
    rig.opencode.set_sessions(&[]);
    rig.handle(9, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_SESSION_NOT_FOUND_REPLY
    );
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.session_model_requests().is_empty());

    rig.opencode.put_session(session_with(Some(PROJECT_DIR)));
    rig.opencode.fail_session_get(500);
    rig.handle(10, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_SESSION_FAILED_REPLY
    );
    rig.opencode.allow_session_get();
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.session_model_requests().is_empty());

    rig.opencode.fail_model_list(503);
    rig.handle(11, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODELS_ERROR_REPLY
    );
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert!(rig.opencode.session_model_requests().is_empty());
    rig.opencode.allow_model_list();

    rig.opencode.fail_session_model(500);
    rig.handle(12, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        VARIANT_SET_FAILED_REPLY
    );
    assert_eq!(rig.opencode.session_model_requests().len(), 1);
    assert_eq!(rig.opencode.model_list_requests().len(), 2);
    rig.opencode.allow_session_model();
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));

    let gets_before = rig.opencode.session_get_requests().len();
    let lists_before = rig.opencode.model_list_requests().len();
    let posts_before = rig.opencode.session_model_requests().len();
    rig.prepare_active_run(CHAT_ID, &session_id, "msg_variant_active");
    rig.handle(13, Some("/variant high")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last().expect("reply"),
        MODEL_BLOCKED_ACTIVE_RUN_REPLY
    );
    assert_eq!(rig.opencode.session_get_requests().len(), gets_before);
    assert_eq!(rig.opencode.model_list_requests().len(), lists_before);
    assert_eq!(rig.opencode.session_model_requests().len(), posts_before);
}

#[tokio::test]
async fn status_includes_model_ref_variant_none_unavailable_and_offline() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session created");
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "mock-model", "providerID": "mockmock", "variant": "high" }
    }));

    rig.handle(2, Some("/status")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[1];
    assert!(
        reply.contains("OpenCode: connected (version 2.7.0)\n"),
        "{reply}"
    );
    assert!(
        reply.contains(&format!(
            "Session: {session_id}\nModel: mockmock/mock-model#high\nActive run: none\nPending confirmations: 0\nPending forms: 0"
        )),
        "{reply}"
    );
    assert!(!reply.contains(PROJECT_DIR), "{reply}");

    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "mock-model", "providerID": "mockmock" }
    }));
    rig.handle(3, Some("/status")).await;
    assert!(
        rig.telegram.sent_non_marker_texts()[2].contains("Model: mockmock/mock-model\n"),
        "{}",
        rig.telegram.sent_non_marker_texts()[2]
    );

    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR }
    }));
    rig.handle(4, Some("/status")).await;
    assert!(rig.telegram.sent_non_marker_texts()[3].contains("Model: none\n"));

    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "bad model\npath", "providerID": "mockmock" }
    }));
    rig.handle(5, Some("/status")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[4];
    assert!(reply.contains("Model: unavailable\n"), "{reply}");
    assert!(!reply.contains("bad model"), "{reply}");
    assert!(
        reply.contains(&format!("Session: {session_id}\n")),
        "{reply}"
    );

    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "mock-model", "providerID": "mockmock" }
    }));
    rig.opencode.fail_session_get(500);
    rig.handle(6, Some("/status")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[5];
    assert!(
        reply.contains(&format!(
            "Session: {session_id}\nModel: unavailable\nActive run: none"
        )),
        "{reply}"
    );
    assert!(reply.contains("Pending confirmations: 0"), "{reply}");
    assert!(reply.contains("Pending forms: 0"), "{reply}");
    rig.opencode.allow_session_get();

    let gets_before = rig.opencode.session_get_requests().len();
    rig.opencode.set_health_error(503);
    rig.handle(7, Some("/status")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[6];
    assert!(
        reply.starts_with("GhostLink is running.\nOpenCode: unavailable\n"),
        "{reply}"
    );
    assert!(
        reply.contains(&format!(
            "Session: {session_id}\nModel: unavailable\nActive run: none"
        )),
        "{reply}"
    );
    assert_eq!(
        rig.opencode.session_get_requests().len(),
        gets_before,
        "offline status must not call get_session for the model line"
    );

    rig.opencode.set_health_ok();
    rig.opencode.put_session(json!({
        "id": session_id,
        "location": { "directory": PROJECT_DIR },
        "model": { "id": "mock-model", "providerID": "mockmock", "variant": "high\nbad" }
    }));
    rig.handle(8, Some("/status")).await;
    let reply = &rig.telegram.sent_non_marker_texts()[7];
    assert!(reply.contains("Model: mockmock/mock-model\n"), "{reply}");
    assert!(!reply.contains("high"), "{reply}");
}

fn streaming_event(event_id: &str, kind: &str, data: Value) -> ServerEvent {
    serde_json::from_value(json!({
        "id": event_id,
        "type": kind,
        "data": data
    }))
    .expect("parse streaming ServerEvent")
}

fn text_delta_event(
    event_id: &str,
    session_id: &str,
    assistant_message_id: &str,
    ordinal: u64,
    delta: &str,
) -> ServerEvent {
    streaming_event(
        event_id,
        "session.text.delta",
        json!({
            "sessionID": session_id,
            "assistantMessageID": assistant_message_id,
            "ordinal": ordinal,
            "delta": delta
        }),
    )
}

fn tool_stream_event(
    event_id: &str,
    session_id: &str,
    call_id: &str,
    name: Option<&str>,
    kind: &str,
) -> ServerEvent {
    let mut data = json!({
        "sessionID": session_id,
        "assistantMessageID": "msg_gen_stream",
        "id": call_id,
    });
    if let Some(name) = name {
        data["name"] = json!(name);
    }
    streaming_event(event_id, kind, data)
}

fn draft_texts(rig: &DialogueRig) -> Vec<String> {
    rig.telegram
        .sent_drafts()
        .into_iter()
        .filter_map(|draft| draft.get("text").and_then(Value::as_str).map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn streaming_text_and_tool_events_send_drafts_then_normal_final_answer() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_millis(5))
            .await;
    rig.handle(100, Some("stream me")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    assert_eq!(rig.run(1).id, 1);

    rig.dialogue
        .handle_server_event(&streaming_event(
            "evt_text_start_1",
            "session.text.started",
            json!({
                "sessionID": session_id,
                "assistantMessageID": "msg_gen_stream",
                "ordinal": 0
            }),
        ))
        .await
        .expect("text started");
    assert!(rig.telegram.sent_drafts().is_empty());

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_text_delta_1",
            &session_id,
            "msg_gen_stream",
            0,
            "Hello",
        ))
        .await
        .expect("text delta");
    wait_for(Duration::from_secs(2), || {
        draft_texts(&rig).last().is_some_and(|text| text == "Hello")
    })
    .await;
    let first = rig
        .telegram
        .sent_drafts()
        .into_iter()
        .next()
        .expect("first draft request");
    assert_eq!(
        first,
        json!({
            "chat_id": CHAT_ID,
            "draft_id": 1,
            "text": "Hello",
            "can_stop": true,
            "keep_on_stop": true
        })
    );

    let called = streaming_event(
        "evt_tool_called_1",
        "session.tool.called",
        json!({
            "sessionID": session_id,
            "assistantMessageID": "msg_gen_stream",
            "id": "call_stream_1",
            "name": "shell",
            "input": { "command": "SECRET_TOOL_COMMAND" },
            "error": { "message": "SECRET_TOOL_ERROR" }
        }),
    );
    rig.dialogue
        .handle_server_event(&called)
        .await
        .expect("tool called");
    wait_for(Duration::from_secs(2), || {
        draft_texts(&rig)
            .last()
            .is_some_and(|text| text.contains("Tool: shell — running\n\nHello"))
    })
    .await;

    rig.dialogue
        .handle_server_event(&tool_stream_event(
            "evt_tool_success_1",
            &session_id,
            "call_stream_1",
            None,
            "session.tool.success",
        ))
        .await
        .expect("tool success");
    wait_for(Duration::from_secs(2), || {
        draft_texts(&rig)
            .last()
            .is_some_and(|text| text.contains("Tool: shell — completed\n\nHello"))
    })
    .await;

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_text_delta_2",
            &session_id,
            "msg_gen_stream",
            0,
            " world",
        ))
        .await
        .expect("second text delta");
    wait_for(Duration::from_secs(2), || {
        draft_texts(&rig)
            .last()
            .is_some_and(|text| text.contains("completed\n\nHello world"))
    })
    .await;

    rig.dialogue
        .handle_server_event(&tool_stream_event(
            "evt_tool_failed_1",
            &session_id,
            "call_stream_1",
            None,
            "session.tool.failed",
        ))
        .await
        .expect("tool failed");
    wait_for(Duration::from_secs(2), || {
        draft_texts(&rig)
            .last()
            .is_some_and(|text| text.contains("Tool: shell — failed\n\nHello world"))
    })
    .await;

    for draft in rig.telegram.sent_drafts() {
        assert_eq!(draft["chat_id"], json!(CHAT_ID));
        assert_eq!(draft["draft_id"], json!(1));
        assert_eq!(draft["can_stop"], json!(true));
        assert_eq!(draft["keep_on_stop"], json!(true));
        let rendered = draft.to_string();
        assert!(!rendered.contains("SECRET_TOOL_COMMAND"), "{rendered}");
        assert!(!rendered.contains("SECRET_TOOL_ERROR"), "{rendered}");
        assert!(!rendered.contains("input"), "{rendered}");
    }
    assert!(rig.telegram.sent_non_marker_messages().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.active_runs().len(), 1);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    let drafts_before_final = rig.telegram.sent_drafts().len();
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    let sent_messages = rig.telegram.sent_non_marker_messages();
    assert_eq!(sent_messages.len(), 1);
    assert_eq!(sent_messages[0]["chat_id"], json!(CHAT_ID));
    assert_eq!(sent_messages[0]["text"], json!(FINAL_ANSWER));
    assert_eq!(sent_messages[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert!(rig.telegram.sent_drafts().len() <= drafts_before_final);

    let requests = rig.telegram.requests();
    let last_draft_index = requests
        .iter()
        .rposition(|request| request.path() == "/bottest-token/sendMessageDraft");
    let final_message_index = requests
        .iter()
        .rposition(|request| request.path() == "/bottest-token/sendMessage");
    assert!(
        last_draft_index
            .is_none_or(|draft| { final_message_index.is_some_and(|message| draft < message) }),
        "no draft may be sent after the final normal message"
    );

    // Late streaming events after the terminal transition are ignored.
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_text_delta_late",
            &session_id,
            "msg_gen_stream",
            0,
            " LATE",
        ))
        .await
        .expect("late delta ignored");
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), drafts_before_final);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

#[tokio::test]
async fn streaming_draft_failure_is_non_fatal_and_final_answer_is_still_delivered() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_millis(5))
            .await;
    rig.handle(101, Some("draft failure")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    rig.telegram.fail_next_draft(500, "Internal Server Error");

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_fail_delta",
            &session_id,
            "msg_gen_stream",
            0,
            "first preview",
        ))
        .await
        .expect("delta handled despite draft failure");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;

    // The failed preview is not retried on its own and the run remains active.
    tokio::time::sleep(Duration::from_millis(30)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), 1);
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert!(rig.telegram.sent_non_marker_messages().is_empty());

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

#[tokio::test]
async fn streaming_ignores_malformed_duplicate_other_session_and_non_private_drafts() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_millis(5))
            .await;
    rig.handle(102, Some("ignore checks")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");

    // Unknown session with no active run.
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_other_session",
            "ses_other",
            "msg_other",
            0,
            "other session text",
        ))
        .await
        .expect("other session ignored");
    // Active run for a non-positive/group chat id must never receive drafts.
    rig.prepare_active_run(-100_123_456, "ses_group_like", "msg_group");
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_group_delta",
            "ses_group_like",
            "msg_group_assistant",
            0,
            "group text",
        ))
        .await
        .expect("non-private chat ignored");
    // Malformed payloads with secret-looking text never draft or panic.
    let malformed: ServerEvent = serde_json::from_value(json!({
        "id": "evt_malformed",
        "type": "session.text.delta",
        "data": {
            "sessionID": session_id,
            "delta": 42,
            "secret": "MALFORMED_SECRET_TEXT"
        }
    }))
    .expect("parse malformed event");
    rig.dialogue
        .handle_server_event(&malformed)
        .await
        .expect("malformed streaming event ignored");
    let unknown_payload: ServerEvent = serde_json::from_value(json!({
        "id": "evt_malformed_no_session",
        "type": "session.text.ended",
        "data": { "text": "SECRET_WITHOUT_SESSION" }
    }))
    .expect("parse missing session event");
    rig.dialogue
        .handle_server_event(&unknown_payload)
        .await
        .expect("missing session ignored");
    // Unknown event kind remains ignored at debug level.
    rig.dialogue
        .handle_server_event(&streaming_event(
            "evt_unknown",
            "session.text.future",
            json!({ "sessionID": session_id, "secret": "FUTURE_SECRET" }),
        ))
        .await
        .expect("unknown kind ignored");
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert!(
        rig.telegram.sent_drafts().is_empty(),
        "no drafts for other/inactive sessions or malformed events"
    );

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_dedup",
            &session_id,
            "msg_gen_stream",
            0,
            "Dup",
        ))
        .await
        .expect("valid delta");
    wait_for(Duration::from_secs(2), || {
        draft_texts(&rig).last().is_some_and(|text| text == "Dup")
    })
    .await;
    let drafts_after_first = rig.telegram.sent_drafts().len();
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_dedup",
            &session_id,
            "msg_gen_stream",
            0,
            "Dup",
        ))
        .await
        .expect("duplicate delta ignored");
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), drafts_after_first);
    assert!(
        draft_texts(&rig).iter().all(|text| text == "Dup"),
        "duplicate event must not double-append text"
    );
    assert!(rig.telegram.sent_non_marker_messages().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Running);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
}

#[tokio::test]
async fn pending_streaming_draft_is_aborted_before_final_answer() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_secs(60))
            .await;
    rig.handle(103, Some("slow draft")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_first",
            &session_id,
            "msg_gen_stream",
            0,
            "First",
        ))
        .await
        .expect("first delta");
    wait_for(Duration::from_secs(2), || {
        draft_texts(&rig).last().map(String::as_str) == Some("First")
    })
    .await;
    assert_eq!(rig.telegram.sent_drafts().len(), 1);

    // This update is pending behind the 60s throttle.
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_second",
            &session_id,
            "msg_gen_stream",
            0,
            " Second",
        ))
        .await
        .expect("second delta");
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), 1);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.telegram.sent_drafts().len(), 1);
    assert_eq!(draft_texts(&rig), vec!["First".to_owned()]);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    let requests = rig.telegram.requests();
    let last_draft_index = requests
        .iter()
        .rposition(|request| request.path() == "/bottest-token/sendMessageDraft")
        .expect("first draft request");
    let final_message_index = requests
        .iter()
        .rposition(|request| request.path() == "/bottest-token/sendMessage")
        .expect("final message request");
    assert!(last_draft_index < final_message_index);
}

#[tokio::test]
async fn cancel_aborts_pending_draft_and_queued_next_run_uses_distinct_draft_id() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_secs(60))
            .await;
    rig.handle(104, Some("first run")).await;
    let session_id = rig.session().expect("session");
    assert_eq!(rig.run(1).id, 1);

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_run1_first",
            &session_id,
            "msg_gen_run1",
            0,
            "Run one",
        ))
        .await
        .expect("run 1 delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;
    assert_eq!(
        rig.telegram.sent_drafts()[0],
        json!({
            "chat_id": CHAT_ID,
            "draft_id": 1,
            "text": "Run one",
            "can_stop": true,
            "keep_on_stop": true
        })
    );

    // Pending behind the long throttle; /cancel must discard it.
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_run1_second",
            &session_id,
            "msg_gen_run1",
            0,
            " pending",
        ))
        .await
        .expect("run 1 pending delta");

    rig.handle(105, Some("/cancel")).await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![CANCEL_REQUESTED_REPLY.to_owned()]
    );
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), 1);
    assert_eq!(draft_texts(&rig), vec!["Run one".to_owned()]);

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert!(rig.active_runs().is_empty());

    rig.handle(106, Some("after cancel")).await;
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.active_runs()[0].id, 2);

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_run2_first",
            &session_id,
            "msg_gen_run2",
            0,
            "Run two",
        ))
        .await
        .expect("run 2 delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 2
    })
    .await;
    let drafts = rig.telegram.sent_drafts();
    assert_eq!(
        drafts[1],
        json!({
            "chat_id": CHAT_ID,
            "draft_id": 2,
            "text": "Run two",
            "can_stop": true,
            "keep_on_stop": true
        })
    );
    assert!(drafts[0]["draft_id"] != drafts[1]["draft_id"]);
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert_eq!(rig.run(2).status, RunStatus::Running);
}

#[tokio::test]
async fn queued_next_run_uses_distinct_draft_id_and_discards_previous_pending_draft() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_secs(60))
            .await;
    rig.handle(107, Some("first queued")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    assert_eq!(rig.run(1).id, 1);

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_q_run1",
            &session_id,
            "msg_gen_run1",
            0,
            "First",
        ))
        .await
        .expect("run 1 delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_q_run1_pending",
            &session_id,
            "msg_gen_run1",
            0,
            " pending",
        ))
        .await
        .expect("run 1 pending delta");
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            attachments: Vec::new(),
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "queued prompt".to_owned(),
            prompt_message_id: "msg_queued_stream".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue next prompt");

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");

    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
    assert_eq!(active[0].status, RunStatus::Running);
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(
        rig.opencode.prompt_requests()[1].json()["id"],
        json!("msg_queued_stream")
    );
    assert_eq!(rig.telegram.sent_drafts().len(), 1);
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), 1);

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_q_run2",
            &session_id,
            "msg_gen_run2",
            0,
            "Two",
        ))
        .await
        .expect("run 2 delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 2
    })
    .await;
    let drafts = rig.telegram.sent_drafts();
    assert_eq!(
        drafts[0],
        json!({
            "chat_id": CHAT_ID,
            "draft_id": 1,
            "text": "First",
            "can_stop": true,
            "keep_on_stop": true
        })
    );
    assert_eq!(
        drafts[1],
        json!({
            "chat_id": CHAT_ID,
            "draft_id": 2,
            "text": "Two",
            "can_stop": true,
            "keep_on_stop": true
        })
    );
    assert!(drafts[0]["draft_id"] != drafts[1]["draft_id"]);
    assert!(
        draft_texts(&rig)
            .iter()
            .all(|text| !text.contains("pending")),
        "pending draft from the previous run must be discarded"
    );
}

#[tokio::test]
async fn reconcile_aborts_pending_draft_before_delivering_final_answer() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_secs(60))
            .await;
    rig.handle(106, Some("reconcile draft")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_rec_first",
            &session_id,
            "msg_gen_stream",
            0,
            "Partial",
        ))
        .await
        .expect("first delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_rec_second",
            &session_id,
            "msg_gen_stream",
            0,
            " pending",
        ))
        .await
        .expect("pending delta");

    rig.opencode.set_active_sessions(&[]);
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    rig.dialogue.reconcile().await.expect("reconcile");

    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.telegram.sent_drafts().len(), 1);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![FINAL_ANSWER.to_owned()]
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(rig.active_runs().is_empty());
}

#[test]
fn streaming_events_and_draft_errors_do_not_log_content() {
    struct LogBuffer(std::sync::Arc<Mutex<Vec<u8>>>);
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
            let rig = DialogueRig::with_projects_and_throttle(
                default_projects(),
                300,
                Duration::from_millis(5),
            )
            .await;
            rig.handle(110, Some("SECRET_PROMPT_TEXT")).await;
            let session_id = rig.session().expect("session");
            rig.telegram.fail_next_draft(400, "Bad Request: invalid draft");

            let malformed: ServerEvent = serde_json::from_value(json!({
                "id": "evt_log_malformed",
                "type": "session.text.delta",
                "data": { "sessionID": session_id, "delta": 0, "secret": "SECRET_MALFORMED_PAYLOAD" }
            }))
            .expect("parse malformed");
            rig.dialogue
                .handle_server_event(&malformed)
                .await
                .expect("malformed event ignored");

            rig.dialogue
                .handle_server_event(&text_delta_event(
                    "evt_log_delta",
                    &session_id,
                    "msg_gen_log",
                    0,
                    "SECRET_ASSISTANT_TEXT",
                ))
                .await
                .expect("delta handled");
            wait_for(Duration::from_secs(2), || {
                rig.telegram.sent_drafts().len() == 1
            })
            .await;

            rig.dialogue
                .handle_server_event(&streaming_event(
                    "evt_log_tool",
                    "session.tool.called",
                    json!({
                        "sessionID": session_id,
                        "assistantMessageID": "msg_gen_log",
                        "id": "call_log",
                        "name": "SECRET TOOL NAME WITH SPACES",
                        "input": { "command": "SECRET_TOOL_COMMAND" },
                        "error": { "message": "SECRET_TOOL_ERROR" }
                    }),
                ))
                .await
                .expect("tool handled");
            wait_for(Duration::from_secs(2), || {
                rig.telegram.sent_drafts().len() == 2
            })
            .await;

            let drafts = rig.telegram.sent_drafts();
            assert_eq!(drafts.len(), 2);
            assert_eq!(drafts[0]["text"], json!("SECRET_ASSISTANT_TEXT"));
            assert!(
                drafts[1]["text"]
                    .as_str()
                    .is_some_and(|text| text.contains("Tool — running"))
            );
            for draft in &drafts {
                let rendered = draft.to_string();
                assert!(!rendered.contains("SECRET_TOOL_COMMAND"), "{rendered}");
                assert!(!rendered.contains("SECRET_TOOL_NAME"), "{rendered}");
                assert!(!rendered.contains("SECRET_TOOL_ERROR"), "{rendered}");
                assert!(!rendered.contains("SECRET_MALFORMED"), "{rendered}");
                assert!(!rendered.contains("SECRET_PROMPT_TEXT"), "{rendered}");
            }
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
        "SECRET_PROMPT_TEXT",
        "SECRET_ASSISTANT_TEXT",
        "SECRET_MALFORMED_PAYLOAD",
        "SECRET_TOOL_COMMAND",
        "SECRET_TOOL_NAME",
        "SECRET_TOOL_ERROR",
        "Bad Request: invalid draft",
    ] {
        assert!(
            !logs.contains(secret),
            "secret leaked to logs: {secret}: {logs}"
        );
    }
}

#[tokio::test]
async fn streaming_drafts_are_isolated_per_chat_and_session() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_millis(5))
            .await;
    rig.handle(108, Some("chat one prompt")).await;
    let first_session = rig.session().expect("first session");
    rig.prepare_active_run(OTHER_CHAT_ID, "ses_other_chat", "msg_other_chat");
    assert_eq!(rig.run(1).id, 1);
    assert_eq!(rig.run(2).id, 2);

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_chat1",
            &first_session,
            "msg_gen_chat1",
            0,
            "Chat one preview",
        ))
        .await
        .expect("chat one delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_chat2",
            "ses_other_chat",
            "msg_gen_chat2",
            0,
            "Chat two preview",
        ))
        .await
        .expect("chat two delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 2
    })
    .await;

    let drafts = rig.telegram.sent_drafts();
    assert_eq!(
        drafts[0],
        json!({
            "chat_id": CHAT_ID,
            "draft_id": 1,
            "text": "Chat one preview",
            "can_stop": true,
            "keep_on_stop": true
        })
    );
    assert_eq!(
        drafts[1],
        json!({
            "chat_id": OTHER_CHAT_ID,
            "draft_id": 2,
            "text": "Chat two preview",
            "can_stop": true,
            "keep_on_stop": true
        })
    );
    assert_ne!(drafts[0]["chat_id"], drafts[1]["chat_id"]);
    assert_ne!(drafts[0]["draft_id"], drafts[1]["draft_id"]);
}

#[tokio::test]
async fn native_draft_stop_interrupts_once_clears_queue_suppresses_drafts_and_notifies_on_event() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_secs(60))
            .await;
    rig.handle(200, Some("slow work")).await;
    let session_id = rig.session().expect("session");
    assert_eq!(rig.run(1).id, 1);
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            attachments: Vec::new(),
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "queued to clear".to_owned(),
            prompt_message_id: "msg_queued_native_stop".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue queued prompt");

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_stop_first",
            &session_id,
            "msg_gen_stop",
            0,
            "Working",
        ))
        .await
        .expect("first delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;
    assert_eq!(rig.telegram.sent_drafts()[0]["can_stop"], json!(true));
    assert_eq!(rig.telegram.sent_drafts()[0]["keep_on_stop"], json!(true));
    // Pending behind the long throttle; the native stop must discard it.
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_stop_pending",
            &session_id,
            "msg_gen_stop",
            0,
            " pending",
        ))
        .await
        .expect("pending delta");

    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("native stop");
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.opencode.interrupt_requests()[0].target,
        format!("/api/session/{session_id}/interrupt?resume=false")
    );
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("queue count"),
        0
    );
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.active_runs().len(), 1);
    assert!(rig.telegram.sent_non_marker_texts().is_empty());
    assert!(rig.telegram.answer_callback_requests().is_empty());
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), 1);

    // New streaming events for the stopped run cannot respawn drafts.
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_stop_after",
            &session_id,
            "msg_gen_stop",
            0,
            " after stop",
        ))
        .await
        .expect("late delta ignored");
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.telegram.sent_drafts().len(), 1);

    // Duplicate/replayed stops cannot interrupt a second time.
    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("duplicate native stop");
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert!(rig.telegram.sent_non_marker_texts().is_empty());

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert!(rig.active_runs().is_empty());
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![RUN_ABORTED_NOTICE.to_owned()]
    );
    assert_eq!(rig.telegram.sent_drafts().len(), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

#[tokio::test]
async fn native_draft_stop_ignores_unknown_inactive_wrong_chat_and_invalid_ids() {
    let rig = DialogueRig::new().await;

    // No active run and invalid identifiers do nothing.
    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("no active run ignored");
    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 0)
        .await
        .expect("zero draft id ignored");
    rig.dialogue
        .handle_stopped_generation(CHAT_ID, -1)
        .await
        .expect("negative draft id ignored");
    rig.dialogue
        .handle_stopped_generation(0, 1)
        .await
        .expect("non-positive chat ignored");
    assert!(rig.opencode.interrupt_requests().is_empty());
    assert!(rig.telegram.sent_non_marker_texts().is_empty());

    rig.handle(201, Some("protected work")).await;
    let session_id = rig.session().expect("session");
    assert_eq!(rig.run(1).id, 1);

    // A different allowlisted private chat cannot stop chat 1's run.
    rig.dialogue
        .handle_stopped_generation(OTHER_CHAT_ID, 1)
        .await
        .expect("wrong chat ignored");
    // Unknown draft/run IDs are ignored.
    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 999)
        .await
        .expect("unknown draft ignored");
    assert!(rig.opencode.interrupt_requests().is_empty());
    assert!(rig.telegram.sent_non_marker_texts().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Running);

    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("valid stop");
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(rig.telegram.answer_callback_requests().len(), 0);

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![RUN_ABORTED_NOTICE.to_owned()]
    );

    // Inactive run IDs are ignored after terminal finalization too.
    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("inactive draft ignored");
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![RUN_ABORTED_NOTICE.to_owned()]
    );
}

#[tokio::test]
async fn native_draft_stop_interrupt_failure_notifies_once_without_retry_and_keeps_queue() {
    let rig =
        DialogueRig::with_projects_and_throttle(default_projects(), 300, Duration::from_secs(60))
            .await;
    rig.handle(202, Some("work that fails to stop")).await;
    let session_id = rig.session().expect("session");
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            attachments: Vec::new(),
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: "kept queued".to_owned(),
            prompt_message_id: "msg_kept_after_stop_failure".to_owned(),
            priority: 0,
            created_at: MESSAGE_DATE,
        })
        .expect("enqueue queued prompt");
    rig.opencode.fail_interrupt(503);

    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_stop_fail_first",
            &session_id,
            "msg_gen_stop_fail",
            0,
            "Still running",
        ))
        .await
        .expect("first delta");
    wait_for(Duration::from_secs(2), || {
        rig.telegram.sent_drafts().len() == 1
    })
    .await;
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_stop_fail_pending",
            &session_id,
            "msg_gen_stop_fail",
            0,
            " pending",
        ))
        .await
        .expect("pending delta");

    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("failed interrupt handled");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![STOP_FAILED_NOTICE.to_owned()]
    );
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("queue count"),
        1
    );
    assert_eq!(rig.telegram.sent_drafts().len(), 1);

    // Drafts stay stopped and duplicate stops neither retry nor re-notify.
    rig.dialogue
        .handle_server_event(&text_delta_event(
            "evt_stop_fail_after",
            &session_id,
            "msg_gen_stop_fail",
            0,
            " after failure",
        ))
        .await
        .expect("late delta ignored");
    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("duplicate stop ignored");
    rig.drain_outbox().await;
    tokio::time::sleep(Duration::from_millis(25)).await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![STOP_FAILED_NOTICE.to_owned()]
    );
    assert_eq!(rig.telegram.sent_drafts().len(), 1);

    // The preserved queue still runs after the active run finishes normally.
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[1].json()["id"],
        json!("msg_kept_after_stop_failure")
    );
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("kept queued\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
    assert_eq!(active[0].status, RunStatus::Running);
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
}

#[tokio::test]
async fn native_draft_stop_logs_identifiers_and_static_fields_only() {
    let capture = LogCapture::start();
    let rig = DialogueRig::new().await;
    rig.handle(203, Some("SECRET_NATIVE_STOP_PROMPT")).await;
    rig.opencode.fail_interrupt(503);

    rig.dialogue
        .handle_stopped_generation(CHAT_ID, 1)
        .await
        .expect("failed interrupt handled");
    rig.drain_outbox().await;

    let logs = capture.contents();
    assert!(logs.contains("native draft stop"), "{logs}");
    assert!(logs.contains("error_kind"), "{logs}");
    assert!(logs.contains("status"), "{logs}");
    assert!(!logs.contains("SECRET_NATIVE_STOP_PROMPT"), "{logs}");
    assert!(!logs.contains("InternalError"), "{logs}");
    assert!(!logs.contains("interrupt failed"), "{logs}");
}

fn stale_confirm_data(keyboard: &Value) -> String {
    button_data(keyboard, STALE_MESSAGE_SEND_BUTTON_TEXT)
}

fn stale_discard_data(keyboard: &Value) -> String {
    button_data(keyboard, STALE_MESSAGE_DISCARD_BUTTON_TEXT)
}

fn stale_key(keyboard: &Value) -> String {
    stale_confirm_data(keyboard)
        .strip_prefix("sa:")
        .expect("sa prefix")
        .to_owned()
}

#[tokio::test]
async fn stale_threshold_boundary_fresh_and_stale_commands_require_confirmation_once() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;

    // Exactly at the threshold is fresh.
    rig.dialogue
        .handle_update(&accepted_update_dated(
            1,
            OWNER_ID,
            CHAT_ID,
            Some("/start"),
            base - 300,
        ))
        .await
        .expect("fresh boundary");
    rig.drain_outbox().await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![START_REPLY.to_owned()]
    );
    assert!(rig.telegram.keyboard_messages().is_empty());

    // Future timestamps (clock skew) are fresh.
    rig.dialogue
        .handle_update(&accepted_update_dated(
            2,
            OWNER_ID,
            CHAT_ID,
            Some("/help"),
            base + 120,
        ))
        .await
        .expect("future timestamp");
    rig.drain_outbox().await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![
            START_REPLY.to_owned(),
            help_text("pult", PROJECT_NAME, "none", "disabled")
        ]
    );

    // One second beyond the threshold is stale: /new must not execute.
    rig.dialogue
        .handle_update(&accepted_update_dated(
            3,
            OWNER_ID,
            CHAT_ID,
            Some("/new"),
            base - 301,
        ))
        .await
        .expect("stale new");
    rig.drain_outbox().await;
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.session().is_none());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["parse_mode"], json!("HTML"));
    let text = keyboards[0]["text"].as_str().expect("confirmation text");
    assert!(text.contains("/new"), "{text}");
    assert!(text.contains("300"), "{text}");
    assert!(text.contains("was not executed"), "{text}");
    let confirm_data = stale_confirm_data(&keyboards[0]["reply_markup"]);
    let discard_data = stale_discard_data(&keyboards[0]["reply_markup"]);
    assert_eq!(
        confirm_data.strip_prefix("sa:"),
        discard_data.strip_prefix("sd:")
    );
    assert!(confirm_data.len() <= 64 && discard_data.len() <= 64);
    let key = stale_key(&keyboards[0]["reply_markup"]);
    assert_eq!(key.len(), 32);
    assert!(
        key.bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    );
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(pending.chat_id, CHAT_ID);
    assert_eq!(pending.from_id, OWNER_ID);
    assert_eq!(pending.session_id, None);
    assert_eq!(pending.prompt_text, "/new");
    assert_eq!(pending.consumed_at, None);
    assert_eq!(pending.expires_at - pending.created_at, 300);
    assert!(pending.message_id.is_some());
    assert!(!format!("{pending:?}").contains("/new"));

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale /new");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert!(rig.session().is_some());
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_STALE_CONFIRMED_REPLY)
    );
    assert_edit_removed_keyboard(
        &rig,
        CHAT_ID,
        pending.message_id.expect("confirmation message id"),
    )
    .await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == NEW_SESSION_REPLY)
    );
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base));

    // Double click/replay never executes the stored message twice.
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("double click");
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn stale_plain_text_is_escaped_and_confirmed_prompt_runs_once_with_no_retry() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    let original = "Run <script>& \"quoted\" </pre> now";
    rig.dialogue
        .handle_update(&accepted_update_dated(
            10,
            OWNER_ID,
            CHAT_ID,
            Some(original),
            base - 1_000,
        ))
        .await
        .expect("stale prompt");
    rig.drain_outbox().await;
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.session().is_none());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    let html = keyboards[0]["text"].as_str().expect("confirmation html");
    assert!(html.contains("&lt;script&gt;&amp;"), "{html}");
    assert!(html.contains("&lt;/pre&gt;"), "{html}");
    assert!(!html.contains("<script>"), "{html}");
    assert!(!html.contains("</pre> now"), "{html}");
    let key = stale_key(&keyboards[0]["reply_markup"]);

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale prompt");
    rig.drain_outbox().await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("{original}\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base));

    // Replayed callback does not prompt again.
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("replay");
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn confirmed_stale_prompt_failure_marks_run_failed_and_never_retries() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    rig.opencode.fail_prompt(500);
    rig.dialogue
        .handle_update(&accepted_update_dated(
            11,
            OWNER_ID,
            CHAT_ID,
            Some("stale prompt that fails"),
            base - 1_000,
        ))
        .await
        .expect("stale prompt");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.run(1).status, RunStatus::Failed);
    assert!(rig.active_runs().is_empty());
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PROMPT_FAILED_REPLY)
    );
    // Replaying the callback never retries the failed prompt.
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("replay");
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn stale_discard_callback_clears_keyboard_and_changes_nothing() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    rig.dialogue
        .handle_update(&accepted_update_dated(
            12,
            OWNER_ID,
            CHAT_ID,
            Some("stale discard body"),
            base - 1_000,
        ))
        .await
        .expect("stale message");
    rig.drain_outbox().await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    let message_id = permission_pending(&rig, &key)
        .message_id
        .expect("message id");
    let messages_before = rig.telegram.sent_non_marker_messages().len();

    let discard = accepted_callback(CallbackAction::StaleMessageDiscard, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard");
    rig.drain_outbox().await;
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.session().is_none());
    assert!(rig.active_runs().is_empty());
    assert_eq!(
        rig.telegram.sent_non_marker_messages().len(),
        messages_before
    );
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_STALE_DISCARDED_REPLY)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base));

    // Replayed discard/confirm after consumption never executes.
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("replayed confirm");
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn stale_long_message_sends_document_before_buttons_and_failures_discard() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let long_text = "A<&>".repeat(1_200);
    rig.dialogue
        .handle_update(&accepted_update_dated(
            13,
            OWNER_ID,
            CHAT_ID,
            Some(&long_text),
            base - 1_000,
        ))
        .await
        .expect("long stale message");
    rig.drain_outbox().await;
    assert!(rig.opencode.requests().is_empty());
    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert!(
        documents[0]
            .filename
            .starts_with(STALE_MESSAGE_DOCUMENT_PREFIX),
        "{}",
        documents[0].filename
    );
    assert!(documents[0].filename.ends_with(".txt"));
    assert_eq!(documents[0].bytes, long_text.as_bytes());
    assert_eq!(
        documents[0].caption.as_deref(),
        Some(STALE_MESSAGE_DOCUMENT_CAPTION)
    );
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["text"], json!(STALE_MESSAGE_DOCUMENT_PROMPT));
    let key = stale_key(&keyboards[0]["reply_markup"]);
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.prompt_text, long_text);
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

    // Document upload failure: no buttons, no pending action, fail-closed notice.
    let failed_text = "B<&>".repeat(1_200);
    rig.telegram
        .fail_next_document(400, "Bad Request: document rejected");
    rig.dialogue
        .handle_update(&accepted_update_dated(
            14,
            OWNER_ID,
            CHAT_ID,
            Some(&failed_text),
            base - 1_000,
        ))
        .await
        .expect("failed long stale message");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("list stale")
            .len(),
        1
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == STALE_MESSAGE_DOCUMENT_FAILED_DISCARDED_NOTICE)
    );
    assert!(rig.opencode.requests().is_empty());

    // Confirmation keyboard send failure: consume the pending action and notify.
    rig.telegram
        .fail_next_send(400, "Bad Request: keyboard rejected");
    rig.dialogue
        .handle_update(&accepted_update_dated(
            15,
            OWNER_ID,
            CHAT_ID,
            Some("short stale message whose keyboard fails"),
            base - 1_000,
        ))
        .await
        .expect("failed keyboard stale message");
    rig.drain_outbox().await;
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("list stale")
            .len(),
        1,
        "failed confirmation action must be consumed"
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == STALE_MESSAGE_DELIVERY_FAILED_DISCARDED_NOTICE)
    );
    assert!(rig.opencode.requests().is_empty());
}

#[tokio::test]
async fn stale_confirmation_rejects_wrong_user_and_ttl_boundary_and_reconciles_expiry() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    rig.dialogue
        .handle_update(&accepted_update_dated(
            16,
            OWNER_ID,
            CHAT_ID,
            Some("stale ttl prompt"),
            base - 1_000,
        ))
        .await
        .expect("stale message");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    let message_id = permission_pending(&rig, &key)
        .message_id
        .expect("message id");

    // Wrong allowlisted user cannot consume or execute.
    let wrong_user = accepted_callback(
        CallbackAction::StaleMessageConfirm,
        &key,
        OTHER_CHAT_ID as u64,
        OTHER_CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&wrong_user)
        .await
        .expect("wrong user");
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.telegram.edit_markup_requests().is_empty());
    assert_eq!(permission_pending(&rig, &key).consumed_at, None);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );

    // Still valid at one second before TTL: discard works.
    clock.advance(299);
    let discard = accepted_callback(CallbackAction::StaleMessageDiscard, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard before expiry");
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base + 299));
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(rig.opencode.requests().is_empty());

    // Create another action and reach the exact expiry boundary.
    rig.dialogue
        .handle_update(&accepted_update_dated(
            17,
            OWNER_ID,
            CHAT_ID,
            Some("stale expired prompt"),
            base - 1_000,
        ))
        .await
        .expect("second stale message");
    let second_keyboard = rig.telegram.last_reply_markup().expect("second keyboard");
    let second_key = stale_key(&second_keyboard);
    let second_message_id = permission_pending(&rig, &second_key)
        .message_id
        .expect("second message id");
    // Second action was created at clock base+299 and expires at base+599.
    clock.set(base + 599);
    let expired_confirm = accepted_callback(
        CallbackAction::StaleMessageConfirm,
        &second_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&expired_confirm)
        .await
        .expect("expired confirm");
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(permission_pending(&rig, &second_key).consumed_at, None);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );

    // Reconcile claims the expired action once, clears its keyboard, notices.
    rig.dialogue.reconcile().await.expect("reconcile expiry");
    rig.drain_outbox().await;
    assert_eq!(
        permission_pending(&rig, &second_key).consumed_at,
        Some(base + 599)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, second_message_id).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == STALE_MESSAGE_EXPIRED_NOTICE)
    );
    let edits_after_first = rig.telegram.edit_markup_requests().len();
    let notices_after_first = rig
        .telegram
        .sent_non_marker_texts()
        .iter()
        .filter(|text| *text == STALE_MESSAGE_EXPIRED_NOTICE)
        .count();
    rig.dialogue.reconcile().await.expect("second reconcile");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.edit_markup_requests().len(), edits_after_first);
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .filter(|text| *text == STALE_MESSAGE_EXPIRED_NOTICE)
            .count(),
        notices_after_first
    );
    assert!(rig.opencode.requests().is_empty());

    // A new action confirmed strictly before its TTL still executes.
    clock.set(base + 700);
    rig.dialogue
        .handle_update(&accepted_update_dated(
            18,
            OWNER_ID,
            CHAT_ID,
            Some("last chance stale prompt"),
            base - 1_000,
        ))
        .await
        .expect("third stale message");
    let third_keyboard = rig.telegram.last_reply_markup().expect("third keyboard");
    let third_key = stale_key(&third_keyboard);
    clock.set(base + 999);
    let valid_confirm = accepted_callback(
        CallbackAction::StaleMessageConfirm,
        &third_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&valid_confirm)
        .await
        .expect("valid confirm");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        rig.opencode.prompt_requests()[0].json()["text"],
        json!(format!(
            "last chance stale prompt\n{TELEGRAM_ORIGIN_MARKER}"
        ))
    );
}

#[tokio::test]
async fn stale_confirmation_persists_across_restart_and_reconcile() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    rig.dialogue
        .handle_update(&accepted_update_dated(
            19,
            OWNER_ID,
            CHAT_ID,
            Some("persisted stale prompt"),
            base - 1_000,
        ))
        .await
        .expect("stale message");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("stale actions")
            .len(),
        1
    );

    let restarted = Arc::new(
        Dialogue::new(
            Arc::new(rig.telegram.client()),
            Arc::new(rig.opencode.client()),
            Arc::clone(&rig.store),
            default_projects(),
            300,
        )
        .with_stale_message_secs(300)
        .with_clock(clock.reader())
        .with_streaming_throttle(Duration::from_millis(5)),
    );
    restarted.reconcile().await.expect("restart reconcile");
    assert_eq!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("stale actions")
            .len(),
        1,
        "unexpired stale action must survive reconciliation"
    );
    assert!(rig.telegram.edit_markup_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    restarted
        .handle_callback(&confirm)
        .await
        .expect("confirm after restart");
    rig.drain_outbox().await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("persisted stale prompt\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base));
}

#[tokio::test]
async fn stale_text_is_not_routed_to_active_form_before_confirmation() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    rig.handle(1, Some("start run")).await;
    let session_id = rig.session().expect("session");
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_stale_text",
            &session_id,
            "Question",
            json!([form_field("q0", "Details", None, json!([]), true)]),
        ))
        .await
        .expect("form created");
    let keyboards_before = rig.telegram.keyboard_messages().len();
    assert_eq!(keyboards_before, 1);

    rig.dialogue
        .handle_update(&accepted_update_dated(
            20,
            OWNER_ID,
            CHAT_ID,
            Some("answer for form"),
            base - 1_000,
        ))
        .await
        .expect("stale text during form");
    rig.drain_outbox().await;
    assert!(rig.opencode.form_reply_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        rig.telegram.keyboard_messages().len(),
        keyboards_before + 1,
        "stale message only adds a confirmation keyboard"
    );
    let confirmation = rig
        .telegram
        .keyboard_messages()
        .into_iter()
        .last()
        .expect("confirmation keyboard");
    assert!(
        confirmation["text"]
            .as_str()
            .expect("confirmation text")
            .contains("answer for form")
    );
    let key = stale_key(&confirmation["reply_markup"]);
    assert_eq!(
        form_pending(&rig, "frm_stale_text").status,
        FormStatus::Active
    );

    // Confirmation dispatches through the normal current-state path, so the
    // now-active free-text form receives the answer exactly once.
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm into form");
    rig.drain_outbox().await;
    let replies = rig.opencode.form_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].json(),
        json!({ "answer": { "q0": "answer for form" } })
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base));
}

#[tokio::test]
async fn confirmed_stale_plain_text_uses_normal_busy_session_choice() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    rig.handle(1, Some("first prompt")).await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.active_runs().len(), 1);

    rig.dialogue
        .handle_update(&accepted_update_dated(
            21,
            OWNER_ID,
            CHAT_ID,
            Some("stale while busy"),
            base - 1_000,
        ))
        .await
        .expect("stale while busy");
    rig.drain_outbox().await;
    // Stale message did not reach busy-choice UX before confirmation.
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    let confirmation = rig.telegram.last_reply_markup().expect("confirmation");
    let key = stale_key(&confirmation);
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm while busy");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.active_runs().len(), 1);
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 2);
    let busy = &keyboards[1]["reply_markup"];
    assert!(busy.to_string().contains(QUEUE_BUTTON_TEXT));
    assert!(busy.to_string().contains(INTERRUPT_BUTTON_TEXT));
    let busy_key = button_data(busy, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("q key")
        .to_owned();
    let busy_pending = permission_pending(&rig, &busy_key);
    assert_eq!(busy_pending.prompt_text, "stale while busy");
    assert_eq!(busy_pending.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == BUSY_SESSION_REPLY)
    );
}

#[tokio::test]
async fn stale_confirmation_and_expiry_logs_never_include_content_or_keys() {
    let capture = LogCapture::start();
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    let secret_text = "SECRET_STALE_PROMPT_TEXT";
    rig.dialogue
        .handle_update(&accepted_update_dated(
            30,
            OWNER_ID,
            CHAT_ID,
            Some(secret_text),
            base - 1_000,
        ))
        .await
        .expect("stale message");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let confirm_data = stale_confirm_data(&keyboard);
    let key = confirm_data.strip_prefix("sa:").expect("sa key").to_owned();
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale");
    rig.drain_outbox().await;

    clock.advance(301);
    let secret_expired = "SECRET_EXPIRED_STALE_TEXT";
    rig.dialogue
        .handle_update(&accepted_update_dated(
            31,
            OWNER_ID,
            CHAT_ID,
            Some(secret_expired),
            base - 1_000,
        ))
        .await
        .expect("second stale message");
    let second_keyboard = rig.telegram.last_reply_markup().expect("second keyboard");
    let second_key = stale_key(&second_keyboard);
    clock.advance(301);
    rig.dialogue.reconcile().await.expect("reconcile expiry");
    rig.drain_outbox().await;

    let logs = capture.contents();
    assert!(
        logs.contains("stale message requires confirmation"),
        "{logs}"
    );
    assert!(
        logs.contains("expired stale message confirmation cleared"),
        "{logs}"
    );
    for secret in [secret_text, secret_expired, &key, &second_key] {
        assert!(!logs.contains(secret), "log leaked secret: {logs}");
    }
}

fn permission_list_item(
    request_id: &str,
    session_id: &str,
    action: &str,
    resources: &[&str],
    save: &[&str],
) -> Value {
    json!({
        "id": request_id,
        "sessionID": session_id,
        "action": action,
        "resources": resources,
        "save": save
    })
}

fn form_list_item(
    form_id: &str,
    session_id: &str,
    title: &str,
    fields: Value,
    state_status: Option<&str>,
) -> Value {
    let mut item = json!({
        "id": form_id,
        "sessionID": session_id,
        "title": title,
        "metadata": { "kind": "question" },
        "fields": fields,
        "futureField": { "ignored": true }
    });
    if let Some(status) = state_status {
        item["state"] = json!({ "status": status });
    }
    item
}

fn set_pending_confirmations(
    rig: &DialogueRig,
    session_id: &str,
    permissions: &[Value],
    forms: &[Value],
) {
    rig.opencode
        .set_pending_permissions(session_id, permissions);
    rig.opencode.set_pending_forms(session_id, forms);
}

fn create_active_run_for_session(rig: &DialogueRig, session_id: &str) {
    lock_store(&rig.store)
        .create_run(
            CHAT_ID,
            session_id,
            Some(&format!("msg_{session_id}")),
            unix_now_secs(),
        )
        .expect("create active run");
}

fn button_keyboard_count(rig: &DialogueRig) -> usize {
    rig.telegram
        .successful_non_marker_messages()
        .iter()
        .filter(|message| message.get("reply_markup").is_some())
        .count()
}

#[tokio::test]
async fn reconcile_recovers_pending_permission_missed_by_sse_and_dedups() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_reconcile_new",
            &session_id,
            "shell",
            &["printf '<b>&ok</b>'"],
            &["printf *"],
        )],
        &[],
    );

    rig.dialogue.reconcile().await.expect("first reconcile");
    rig.dialogue.reconcile().await.expect("second reconcile");

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1, "reconcile must not duplicate UI");
    let keyboard = keyboards[0]["reply_markup"].clone();
    let text = keyboards[0]["text"].as_str().expect("permission text");
    assert!(
        text.contains("printf '&lt;b&gt;&amp;ok&lt;/b&gt;'"),
        "{text}"
    );
    assert!(text.contains("printf *"), "{text}");
    assert_eq!(keyboards[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    assert!(rig.opencode.permission_reply_requests().is_empty());

    let key = button_data(&keyboard, PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po key")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_PERMISSION_CHOICE);
    assert_eq!(
        pending
            .permission
            .as_ref()
            .expect("permission context")
            .request_id,
        "per_reconcile_new"
    );
    assert!(pending.message_id.is_some());
    assert!(pending.consumed_at.is_none());
    assert!(pending.expires_at > unix_now_secs());

    let once = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&once)
        .await
        .expect("permission once callback");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_reconcile_new/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "once" }));

    let replay = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&replay)
        .await
        .expect("replayed callback");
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
async fn reconcile_recovers_long_permission_with_document_before_buttons() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let long_command = format!("echo {}", "x".repeat(4000));
    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_reconcile_long",
            &session_id,
            "shell",
            &[long_command.as_str()],
            &["echo *"],
        )],
        &[],
    );

    rig.dialogue.reconcile().await.expect("reconcile");

    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert!(
        documents[0]
            .filename
            .starts_with(PERMISSION_REQUEST_DOCUMENT_PREFIX)
    );
    assert!(
        String::from_utf8_lossy(&documents[0].bytes).contains(&long_command),
        "document must contain the full command"
    );
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(
        keyboards[0]["text"],
        json!(PERMISSION_REQUEST_DOCUMENT_PROMPT)
    );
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
    assert!(
        document_index < keyboard_index,
        "document must be sent before buttons"
    );
    assert!(rig.opencode.permission_reply_requests().is_empty());
    let keyboard = &keyboards[0]["reply_markup"];
    let key = button_data(keyboard, PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po key")
        .to_owned();
    assert_eq!(
        permission_pending(&rig, &key)
            .permission
            .expect("permission context")
            .request_id,
        "per_reconcile_long"
    );
}

#[tokio::test]
async fn reconcile_permission_delivery_failure_rejects_fail_closed() {
    // Long document upload failure: reject once, no buttons, notice.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let long_command = format!("echo {}", "y".repeat(4000));
    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_reconcile_doc_fail",
            &session_id,
            "shell",
            &[long_command.as_str()],
            &["echo *"],
        )],
        &[],
    );
    rig.telegram.fail_next_document(500, "upload failed");
    rig.dialogue
        .reconcile()
        .await
        .expect("doc failure reconcile");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_reconcile_doc_fail/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert_eq!(button_keyboard_count(&rig), 0);
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE)
    );
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_permission_actions()
            .expect("list")
            .is_empty()
    );

    // Keyboard send failure for short content: action consumed, reject once, notice.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_reconcile_send_fail",
            &session_id,
            "shell",
            &["ls -la"],
            &["ls *"],
        )],
        &[],
    );
    rig.telegram.fail_next_send(500, "buttons failed");
    rig.dialogue
        .reconcile()
        .await
        .expect("send failure reconcile");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_reconcile_send_fail/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    assert_eq!(button_keyboard_count(&rig), 0);
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PERMISSION_REQUEST_DELIVERY_FAILED_DENIED_NOTICE)
    );
    assert!(
        lock_store(&rig.store)
            .permission_request_seen("per_reconcile_send_fail")
            .expect("seen")
    );
}

#[tokio::test]
async fn reconcile_invalidates_local_permission_absent_from_server_without_backend_call() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let event = permission_asked_event(
        "per_local_stale",
        &session_id,
        "shell",
        &["ls -la"],
        &["ls *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("local permission");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = button_data(&keyboard, PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po key")
        .to_owned();
    let message_id = permission_pending(&rig, &key)
        .message_id
        .expect("message id");

    set_pending_confirmations(&rig, &session_id, &[], &[]);
    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(permission_pending(&rig, &key).consumed_at.is_some());
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    rig.drain_outbox().await;
    assert!(
        !rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PERMISSION_EXPIRED_NOTICE)
    );

    let stale = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&stale)
        .await
        .expect("stale callback");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 0);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );

    // A local pending action for a session with no active run is still
    // reconciled and invalidated without any backend decision.
    let rig = DialogueRig::new().await;
    let session_id = "ses_local_without_run";
    let key = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.to_owned()),
            prompt_text: String::new(),
            message_id: Some(701),
            permission: Some(PendingPermission {
                request_id: "per_local_orphan".to_owned(),
                action: "shell".to_owned(),
                resources: vec!["ls".to_owned()],
                save: vec!["ls *".to_owned()],
            }),
            form_id: None,
            created_at: unix_now_secs(),
            expires_at: unix_now_secs() + 300,
        })
        .expect("orphan permission");
    set_pending_confirmations(&rig, session_id, &[], &[]);
    rig.dialogue.reconcile().await.expect("orphan reconcile");
    assert!(permission_pending(&rig, key).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, 701).await;
    assert!(rig.opencode.permission_reply_requests().is_empty());
}

#[tokio::test]
async fn reconcile_preserves_local_permission_when_server_still_pending_and_always_confirm_works() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    for (request_id, command) in [
        ("per_reconcile_keep_a", "echo a"),
        ("per_reconcile_keep_b", "echo b"),
    ] {
        let event =
            permission_asked_event(request_id, &session_id, "shell", &[command], &["echo *"]);
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("local permission");
    }
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 2);
    let key_a = button_data(&keyboards[0]["reply_markup"], PERMISSION_ALWAYS_BUTTON_TEXT)
        .strip_prefix("pa:")
        .expect("pa")
        .to_owned();
    let key_b = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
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
    let preview_count = rig.telegram.keyboard_messages().len();
    assert_eq!(preview_count, 3);

    set_pending_confirmations(
        &rig,
        &session_id,
        &[
            permission_list_item(
                "per_reconcile_keep_a",
                &session_id,
                "shell",
                &["echo a"],
                &["echo *"],
            ),
            permission_list_item(
                "per_reconcile_keep_b",
                &session_id,
                "shell",
                &["echo b"],
                &["echo *"],
            ),
        ],
        &[],
    );
    rig.dialogue.reconcile().await.expect("reconcile");
    rig.dialogue.reconcile().await.expect("second reconcile");

    assert_eq!(
        rig.telegram.keyboard_messages().len(),
        preview_count,
        "existing keyboards must be preserved without duplicates"
    );
    assert!(permission_pending(&rig, &confirm_key).consumed_at.is_none());
    assert!(permission_pending(&rig, &key_b).consumed_at.is_none());
    assert_eq!(
        permission_pending(&rig, &confirm_key).message_id,
        Some(confirm_message)
    );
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
        format!("/api/session/{session_id}/permission/per_reconcile_keep_a/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "always" }));
    assert!(permission_pending(&rig, &key_b).consumed_at.is_none());

    let once_b = accepted_callback(CallbackAction::PermissionOnce, &key_b, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&once_b)
        .await
        .expect("sibling still usable");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 2);
    assert_eq!(
        replies[1].path(),
        format!("/api/session/{session_id}/permission/per_reconcile_keep_b/reply")
    );
    assert_eq!(replies[1].json(), json!({ "decision": "once" }));
}

#[tokio::test]
async fn reconcile_permission_fetch_error_preserves_local_and_reconciles_other_session() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_one = rig.session().expect("session");
    let session_two = "ses_reconcile_second";
    create_active_run_for_session(&rig, session_two);
    rig.opencode
        .set_active_sessions(&[session_one.as_str(), session_two]);
    let local_event = permission_asked_event(
        "per_local_keep",
        &session_one,
        "shell",
        &["echo keep"],
        &["echo *"],
    );
    rig.dialogue
        .handle_server_event(&local_event)
        .await
        .expect("local permission");
    let local_key = button_data(
        &rig.telegram.last_reply_markup().expect("keyboard"),
        PERMISSION_ONCE_BUTTON_TEXT,
    )
    .strip_prefix("po:")
    .expect("po")
    .to_owned();
    let local_message_id = permission_pending(&rig, &local_key)
        .message_id
        .expect("message id");

    // Permissions list succeeds empty for session one, but forms list fails:
    // the session must fail safe and keep its local confirmation untouched.
    rig.opencode.set_pending_permissions(&session_one, &[]);
    rig.opencode.fail_form_list(&session_one, 503);
    set_pending_confirmations(
        &rig,
        session_two,
        &[permission_list_item(
            "per_other_session",
            session_two,
            "shell",
            &["echo other"],
            &["echo *"],
        )],
        &[],
    );

    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(permission_pending(&rig, &local_key).consumed_at.is_none());
    assert!(
        !rig.telegram
            .edit_markup_requests()
            .iter()
            .any(|request| { request["message_id"] == json!(local_message_id) })
    );
    assert!(rig.opencode.permission_reply_requests().is_empty());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(
        keyboards.len(),
        2,
        "other session confirmation must be sent"
    );
    let other_key = button_data(&keyboards[1]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    assert_eq!(
        permission_pending(&rig, &other_key)
            .permission
            .expect("context")
            .request_id,
        "per_other_session"
    );
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| {
                path == format!("/api/session/{session_one}/permission")
            })
            .len(),
        1
    );
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| {
                path == format!("/api/session/{session_one}/form")
            })
            .len(),
        1
    );
}

#[tokio::test]
async fn reconcile_malformed_confirmation_response_preserves_local_state() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let event = permission_asked_event(
        "per_local_malformed",
        &session_id,
        "shell",
        &["echo keep"],
        &["echo *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("local permission");
    let key = button_data(
        &rig.telegram.last_reply_markup().expect("keyboard"),
        PERMISSION_ONCE_BUTTON_TEXT,
    )
    .strip_prefix("po:")
    .expect("po")
    .to_owned();
    set_pending_confirmations(
        &rig,
        &session_id,
        &[json!({
            "id": "   ",
            "sessionID": session_id,
            "action": "shell",
            "resources": ["echo bad"]
        })],
        &[],
    );
    rig.dialogue.reconcile().await.expect("malformed reconcile");
    assert!(permission_pending(&rig, &key).consumed_at.is_none());
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
}

#[tokio::test]
async fn reconcile_ignores_server_pending_for_session_without_active_run() {
    let rig = DialogueRig::new().await;
    let session_id = "ses_orphan_inactive";
    set_pending_confirmations(
        &rig,
        session_id,
        &[permission_list_item(
            "per_orphan",
            session_id,
            "shell",
            &["echo orphan"],
            &["echo *"],
        )],
        &[form_list_item(
            "frm_orphan",
            session_id,
            "Orphan form",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("Alpha", "Alpha", None)]),
                false,
            )]),
            None,
        )],
    );
    rig.dialogue.reconcile().await.expect("reconcile");

    assert!(rig.telegram.sent_non_marker_messages().is_empty());
    assert!(rig.opencode.permission_reply_requests().is_empty());
    assert_no_form_backend_calls(&rig);
    assert!(
        rig.opencode
            .requests_matching("GET", |path| path.contains(session_id))
            .is_empty(),
        "inactive sessions without local confirmations must not be queried"
    );
}

#[tokio::test]
async fn reconcile_recovers_pending_form_missed_by_sse_dedups_preserves_progress_and_answers() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let fields = json!([
        form_field(
            "q0",
            "Pick one",
            Some("Choose <one>"),
            form_options(&[("Alpha", "Alpha", None), ("Beta", "Beta", None)]),
            false,
        ),
        form_field("q1", "Describe", None, json!([]), true),
    ]);
    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[form_list_item(
            "frm_reconcile_1",
            &session_id,
            "Questions <b>&",
            fields,
            Some("pending"),
        )],
    );

    rig.dialogue.reconcile().await.expect("first reconcile");
    rig.dialogue.reconcile().await.expect("second reconcile");

    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1, "reconcile must not duplicate form UI");
    let text = keyboards[0]["text"].as_str().expect("form text");
    assert!(text.contains("Questions &lt;b&gt;&amp;"), "{text}");
    assert!(text.contains("Pick one"), "{text}");
    assert_eq!(keyboards[0]["parse_mode"], json!(FORMATTED_PARSE_MODE));
    let first_keyboard = keyboards[0]["reply_markup"].clone();
    let first_key = form_cancel_key(&first_keyboard);
    let first_action = form_action_for(&rig, &first_key);
    assert_eq!(first_action.kind, PENDING_ACTION_KIND_FORM_CHOICE);
    assert!(first_action.message_id.is_some());
    assert!(first_action.consumed_at.is_none());
    let form = form_pending(&rig, "frm_reconcile_1");
    assert_eq!(form.status, FormStatus::Active);
    assert_eq!(form.current_field, 0);
    assert!(form.expires_at > unix_now_secs());
    assert_no_form_backend_calls(&rig);

    let (same_key, option_index) = form_option_button_data(&first_keyboard, "Alpha");
    assert_eq!(same_key, first_key);
    let choice = accepted_form_option_callback(&first_key, option_index, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&choice)
        .await
        .expect("option answer");
    assert_no_form_backend_calls(&rig);
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 2);
    let form = form_pending(&rig, "frm_reconcile_1");
    assert_eq!(form.current_field, 1);
    assert_eq!(form.answers.get("q0"), Some(&json!("Alpha")));
    let second_keyboard = keyboards[1]["reply_markup"].clone();
    let second_key = form_cancel_key(&second_keyboard);
    assert_ne!(second_key, first_key);

    // A repeated reconcile while the server still reports the form must keep
    // the advanced field, accumulated answer, and current action untouched.
    rig.dialogue.reconcile().await.expect("progress reconcile");
    assert_eq!(rig.telegram.keyboard_messages().len(), 2);
    let form = form_pending(&rig, "frm_reconcile_1");
    assert_eq!(form.current_field, 1);
    assert_eq!(form.answers.get("q0"), Some(&json!("Alpha")));
    assert!(form_action_for(&rig, &second_key).consumed_at.is_none());
    assert_no_form_backend_calls(&rig);

    rig.handle(2, Some("free form answer")).await;
    let replies = rig.opencode.form_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/form/frm_reconcile_1/reply")
    );
    assert_eq!(
        replies[0].json(),
        json!({ "answer": { "q0": "Alpha", "q1": "free form answer" } })
    );
    assert_eq!(
        form_pending(&rig, "frm_reconcile_1").status,
        FormStatus::Settled
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(rig.opencode.form_cancel_requests().is_empty());
}

#[tokio::test]
async fn reconcile_recovered_long_form_document_and_delivery_failures_cancel_fail_safe() {
    // Long form content: document before controls.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let long_description = "z".repeat(4000);
    let fields = json!([form_field(
        "q0",
        "Long question",
        Some(long_description.as_str()),
        json!([]),
        true,
    )]);
    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[form_list_item(
            "frm_reconcile_long",
            &session_id,
            "Long form",
            fields,
            None,
        )],
    );
    rig.dialogue.reconcile().await.expect("long form reconcile");
    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert!(
        documents[0]
            .filename
            .starts_with(FORM_REQUEST_DOCUMENT_PREFIX)
    );
    assert!(String::from_utf8_lossy(&documents[0].bytes).contains(&long_description));
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert!(
        keyboards[0]["text"]
            .as_str()
            .expect("text")
            .contains("attached above")
    );
    let requests = rig.telegram.requests();
    let document_index = requests
        .iter()
        .position(|request| request.path() == "/bottest-token/sendDocument")
        .expect("document request");
    let controls_index = requests
        .iter()
        .position(|request| {
            request.path() == "/bottest-token/sendMessage"
                && request.json().get("reply_markup").is_some()
        })
        .expect("controls request");
    assert!(document_index < controls_index);
    assert_no_form_backend_calls(&rig);

    // Long document failure: no controls, cancel fail-safe once, notice.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let long_description = "w".repeat(4000);
    let fields = json!([form_field(
        "q0",
        "Long failure",
        Some(long_description.as_str()),
        json!([]),
        true,
    )]);
    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[form_list_item(
            "frm_reconcile_doc_fail",
            &session_id,
            "Long failure form",
            fields,
            None,
        )],
    );
    rig.telegram.fail_next_document(500, "upload failed");
    rig.dialogue.reconcile().await.expect("form doc failure");
    assert_eq!(button_keyboard_count(&rig), 0);
    let cancels = rig.opencode.form_cancel_requests();
    assert_eq!(cancels.len(), 1);
    assert_eq!(
        response_query_value(&cancels[0].target, "message").as_deref(),
        Some(FORM_DELIVERY_FAILED_CANCEL_MESSAGE)
    );
    assert_eq!(
        form_pending(&rig, "frm_reconcile_doc_fail").status,
        FormStatus::Cancelled
    );
    assert!(rig.opencode.form_reply_requests().is_empty());
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_REQUEST_DOCUMENT_FAILED_CANCELLED_NOTICE)
    );

    // Short form controls failure: no answer buttons, cancel fail-safe once.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let fields = json!([form_field(
        "q0",
        "Pick",
        None,
        form_options(&[("Alpha", "Alpha", None)]),
        false,
    )]);
    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[form_list_item(
            "frm_reconcile_send_fail",
            &session_id,
            "Short failure form",
            fields,
            None,
        )],
    );
    rig.telegram.fail_next_send(500, "controls failed");
    rig.dialogue
        .reconcile()
        .await
        .expect("form controls failure");
    assert_eq!(button_keyboard_count(&rig), 0);
    let cancels = rig.opencode.form_cancel_requests();
    assert_eq!(cancels.len(), 1);
    assert_eq!(
        response_query_value(&cancels[0].target, "message").as_deref(),
        Some(FORM_DELIVERY_FAILED_CANCEL_MESSAGE)
    );
    assert_eq!(
        form_pending(&rig, "frm_reconcile_send_fail").status,
        FormStatus::Cancelled
    );
    assert!(rig.opencode.form_reply_requests().is_empty());
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_REQUEST_CONTROLS_FAILED_CANCELLED_NOTICE)
    );
}

#[tokio::test]
async fn reconcile_invalidates_local_form_absent_from_server_and_never_recreates_terminal() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let fields = json!([form_field(
        "q0",
        "Pick",
        None,
        form_options(&[("Alpha", "Alpha", None)]),
        false,
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_local_stale",
            &session_id,
            "Local stale form",
            fields.clone(),
        ))
        .await
        .expect("local form");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("message id");
    let key_count = rig.telegram.keyboard_messages().len();
    assert_eq!(key_count, 1);

    set_pending_confirmations(&rig, &session_id, &[], &[]);
    rig.dialogue.reconcile().await.expect("reconcile");

    let form = form_pending(&rig, "frm_local_stale");
    assert_eq!(form.status, FormStatus::Cancelled);
    assert!(form.title.is_empty());
    assert!(form.fields.is_empty());
    assert!(form.answers.is_empty());
    assert!(form_action_for(&rig, &key).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert_no_form_backend_calls(&rig);
    rig.drain_outbox().await;
    assert!(
        !rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_EXPIRED_NOTICE || text == FORM_CANCELLED_NOTICE)
    );

    let stale = accepted_callback(CallbackAction::FormCancel, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&stale)
        .await
        .expect("stale callback");
    assert_no_form_backend_calls(&rig);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );

    // Even if the server still reports the terminal form ID as pending, local
    // terminal state is preserved and the form is never recreated or re-shown.
    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[form_list_item(
            "frm_local_stale",
            &session_id,
            "Local stale form",
            fields.clone(),
            None,
        )],
    );
    rig.dialogue.reconcile().await.expect("terminal reconcile");
    assert_eq!(rig.telegram.keyboard_messages().len(), key_count);
    assert_eq!(
        form_pending(&rig, "frm_local_stale").status,
        FormStatus::Cancelled
    );
    assert_no_form_backend_calls(&rig);

    // A local active form for a session without an active run is queried and
    // invalidated without a backend cancel call.
    let rig = DialogueRig::new().await;
    let session_id = "ses_form_orphan";
    let key = "efefefefefefefefefefefefefefefef";
    lock_store(&rig.store)
        .create_pending_form(&NewPendingForm {
            form_id: "frm_orphan".to_owned(),
            session_id: session_id.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            title: "Orphan form".to_owned(),
            fields: vec![PendingFormField {
                key: "q0".to_owned(),
                title: "Pick".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: false,
            }],
            created_at: unix_now_secs(),
            expires_at: unix_now_secs() + 300,
        })
        .expect("orphan form");
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.to_owned()),
            prompt_text: String::new(),
            message_id: Some(801),
            permission: None,
            form_id: Some("frm_orphan".to_owned()),
            created_at: unix_now_secs(),
            expires_at: unix_now_secs() + 300,
        })
        .expect("orphan form action");
    set_pending_confirmations(&rig, session_id, &[], &[]);
    rig.dialogue
        .reconcile()
        .await
        .expect("orphan form reconcile");
    assert_eq!(
        form_pending(&rig, "frm_orphan").status,
        FormStatus::Cancelled
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, 801).await;
    assert_no_form_backend_calls(&rig);
}

#[tokio::test]
async fn reconcile_treats_non_pending_form_state_as_settled_not_pending() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let fields = json!([form_field(
        "q0",
        "Pick",
        None,
        form_options(&[("Alpha", "Alpha", None)]),
        false,
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_state_answered",
            &session_id,
            "Answered form",
            fields.clone(),
        ))
        .await
        .expect("local form");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let message_id = form_action_for(&rig, &key).message_id.expect("message id");
    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[
            form_list_item(
                "frm_state_answered",
                &session_id,
                "Answered form",
                fields.clone(),
                Some("answered"),
            ),
            form_list_item(
                "frm_state_cancelled_new",
                &session_id,
                "Cancelled form",
                fields,
                Some("cancelled"),
            ),
        ],
    );

    rig.dialogue.reconcile().await.expect("state reconcile");

    assert_eq!(
        form_pending(&rig, "frm_state_answered").status,
        FormStatus::Cancelled
    );
    assert!(form_action_for(&rig, &key).consumed_at.is_some());
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert_eq!(rig.telegram.keyboard_messages().len(), 1);
    let missing = lock_store(&rig.store)
        .get_pending_form("frm_state_cancelled_new")
        .expect("get form");
    assert!(
        missing.is_none(),
        "non-pending server form must not be shown"
    );
    assert_no_form_backend_calls(&rig);
}

#[tokio::test]
async fn reconcile_preserves_submitting_form_cleanup_when_server_still_pending() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let now = unix_now_secs();
    let key = "fafafafafafafafafafafafafafafafa";
    lock_store(&rig.store)
        .create_pending_form(&NewPendingForm {
            form_id: "frm_submitting_pending".to_owned(),
            session_id: session_id.clone(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            title: "Submitting form".to_owned(),
            fields: vec![PendingFormField {
                key: "q0".to_owned(),
                title: "Pick".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: false,
            }],
            created_at: now,
            expires_at: now + 300,
        })
        .expect("form");
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: Some(901),
            permission: None,
            form_id: Some("frm_submitting_pending".to_owned()),
            created_at: now,
            expires_at: now + 300,
        })
        .expect("action");
    lock_store(&rig.store)
        .set_pending_form_message_id("frm_submitting_pending", 901)
        .expect("form message");
    let submitted = lock_store(&rig.store)
        .answer_form_option_by_key(
            key,
            OWNER_ID,
            CHAT_ID,
            0,
            "fbfbfbfbfbfbfbfbfbfbfbfbfbfbfbfb",
            now + 300,
            now,
        )
        .expect("claim submit");
    assert!(matches!(
        submitted,
        ghost_link_store::FormOptionOutcome::Submit { .. }
    ));
    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[form_list_item(
            "frm_submitting_pending",
            &session_id,
            "Submitting form",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("Alpha", "Alpha", None)]),
                false,
            )]),
            None,
        )],
    );
    rig.dialogue
        .reconcile()
        .await
        .expect("submitting reconcile");
    assert_eq!(
        form_pending(&rig, "frm_submitting_pending").status,
        FormStatus::Cancelled
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, 901).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_SUBMITTING_RECONCILE_NOTICE)
    );
    assert_no_form_backend_calls(&rig);
    rig.dialogue.reconcile().await.expect("second reconcile");
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .filter(|text| *text == FORM_SUBMITTING_RECONCILE_NOTICE)
            .count(),
        1
    );
    assert_eq!(rig.telegram.keyboard_messages().len(), 0);
}

#[tokio::test]
async fn reconcile_form_fetch_error_preserves_local_form_and_reconciles_other_session() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_one = rig.session().expect("session");
    let session_two = "ses_reconcile_form_second";
    create_active_run_for_session(&rig, session_two);
    rig.opencode
        .set_active_sessions(&[session_one.as_str(), session_two]);
    let fields_one = json!([form_field(
        "q0",
        "Local pick",
        None,
        form_options(&[("Alpha", "Alpha", None)]),
        false,
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_local_keep",
            &session_one,
            "Local keep form",
            fields_one,
        ))
        .await
        .expect("local form");
    let local_keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let local_key = form_cancel_key(&local_keyboard);
    let local_message_id = form_action_for(&rig, &local_key)
        .message_id
        .expect("message id");

    rig.opencode.set_pending_permissions(&session_one, &[]);
    rig.opencode.fail_form_list(&session_one, 500);
    let fields_two = json!([form_field(
        "q0",
        "Other pick",
        None,
        form_options(&[("Beta", "Beta", None)]),
        false,
    )]);
    set_pending_confirmations(
        &rig,
        session_two,
        &[],
        &[form_list_item(
            "frm_other_session",
            session_two,
            "Other form",
            fields_two,
            None,
        )],
    );

    rig.dialogue.reconcile().await.expect("reconcile");

    assert_eq!(
        form_pending(&rig, "frm_local_keep").status,
        FormStatus::Active
    );
    assert!(form_action_for(&rig, &local_key).consumed_at.is_none());
    assert!(
        !rig.telegram
            .edit_markup_requests()
            .iter()
            .any(|request| { request["message_id"] == json!(local_message_id) })
    );
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 2);
    let other_keyboard = keyboards[1]["reply_markup"].clone();
    let other_key = form_cancel_key(&other_keyboard);
    assert_eq!(
        form_pending(&rig, "frm_other_session").status,
        FormStatus::Active
    );
    assert!(form_action_for(&rig, &other_key).consumed_at.is_none());
    assert_no_form_backend_calls(&rig);
}

#[tokio::test]
async fn reconcile_does_not_recreate_or_resubmit_seen_permission_and_terminal_form() {
    // A permission request whose reply failed remains "seen" locally; the
    // server may still report it pending, but reconcile must not re-show or
    // resubmit a decision automatically.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let event = permission_asked_event(
        "per_failed_reply",
        &session_id,
        "shell",
        &["echo once"],
        &["echo *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("local permission");
    let key = button_data(
        &rig.telegram.last_reply_markup().expect("keyboard"),
        PERMISSION_ONCE_BUTTON_TEXT,
    )
    .strip_prefix("po:")
    .expect("po")
    .to_owned();
    rig.opencode.fail_permission_reply(500);
    let once = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&once)
        .await
        .expect("failed permission reply");
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert!(permission_pending(&rig, &key).consumed_at.is_some());
    let keyboard_count = rig.telegram.keyboard_messages().len();

    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_failed_reply",
            &session_id,
            "shell",
            &["echo once"],
            &["echo *"],
        )],
        &[],
    );
    rig.dialogue
        .reconcile()
        .await
        .expect("seen permission reconcile");
    assert_eq!(rig.telegram.keyboard_messages().len(), keyboard_count);
    assert_eq!(rig.opencode.permission_reply_requests().len(), 1);
    assert!(permission_pending(&rig, &key).consumed_at.is_some());

    // A form whose answer reply failed is terminal locally; reconcile must not
    // recreate its UI, resubmit, or call cancel_form when the server still
    // reports it pending.
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let fields = json!([form_field(
        "q0",
        "Pick",
        None,
        form_options(&[("Alpha", "Alpha", None)]),
        false,
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_failed_reply",
            &session_id,
            "Failed reply form",
            fields.clone(),
        ))
        .await
        .expect("local form");
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = form_cancel_key(&keyboard);
    let (_, option_index) = form_option_button_data(&keyboard, "Alpha");
    rig.opencode.fail_form_reply(500);
    let choice = accepted_form_option_callback(&key, option_index, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&choice)
        .await
        .expect("failed form reply");
    assert_eq!(rig.opencode.form_reply_requests().len(), 1);
    assert_eq!(
        form_pending(&rig, "frm_failed_reply").status,
        FormStatus::Cancelled
    );
    let keyboard_count = rig.telegram.keyboard_messages().len();

    set_pending_confirmations(
        &rig,
        &session_id,
        &[],
        &[form_list_item(
            "frm_failed_reply",
            &session_id,
            "Failed reply form",
            fields,
            None,
        )],
    );
    rig.dialogue
        .reconcile()
        .await
        .expect("terminal form reconcile");
    assert_eq!(rig.telegram.keyboard_messages().len(), keyboard_count);
    assert_eq!(rig.opencode.form_reply_requests().len(), 1);
    assert!(rig.opencode.form_cancel_requests().is_empty());
    assert_eq!(
        form_pending(&rig, "frm_failed_reply").status,
        FormStatus::Cancelled
    );
}

#[tokio::test]
async fn reconcile_schedules_expiry_for_recovered_permission_and_form() {
    let rig = DialogueRig::with_ttl(1).await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let fields = json!([form_field(
        "q0",
        "Pick",
        None,
        form_options(&[("Alpha", "Alpha", None)]),
        false,
    )]);
    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_reconcile_expiring",
            &session_id,
            "shell",
            &["echo expiring"],
            &["echo *"],
        )],
        &[form_list_item(
            "frm_reconcile_expiring",
            &session_id,
            "Expiring form",
            fields,
            None,
        )],
    );
    rig.dialogue.reconcile().await.expect("reconcile");
    assert_eq!(rig.telegram.keyboard_messages().len(), 2);

    wait_for(Duration::from_secs(8), || {
        rig.opencode.permission_reply_requests().len() == 1
            && rig.opencode.form_cancel_requests().len() == 1
    })
    .await;
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_reconcile_expiring/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    let cancels = rig.opencode.form_cancel_requests();
    assert_eq!(
        response_query_value(&cancels[0].target, "message").as_deref(),
        Some(FORM_EXPIRED_CANCEL_MESSAGE)
    );
    assert_eq!(
        form_pending(&rig, "frm_reconcile_expiring").status,
        FormStatus::Cancelled
    );
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PERMISSION_EXPIRED_NOTICE)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_EXPIRED_NOTICE)
    );
}

#[tokio::test]
async fn reconcile_expires_persisted_confirmations_that_server_still_lists() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let now = unix_now_secs();
    let key = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: key.to_owned(),
            kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: Some(951),
            permission: Some(PendingPermission {
                request_id: "per_expired_present".to_owned(),
                action: "shell".to_owned(),
                resources: vec!["echo expired".to_owned()],
                save: vec!["echo *".to_owned()],
            }),
            form_id: None,
            created_at: now - 500,
            expires_at: now - 100,
        })
        .expect("expired permission");
    lock_store(&rig.store)
        .create_pending_form(&NewPendingForm {
            form_id: "frm_expired_present".to_owned(),
            session_id: session_id.clone(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            title: "Expired present form".to_owned(),
            fields: vec![PendingFormField {
                key: "q0".to_owned(),
                title: "Pick".to_owned(),
                description: None,
                kind: "string".to_owned(),
                options: vec![PendingFormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: None,
                }],
                custom: false,
            }],
            created_at: now - 500,
            expires_at: now - 100,
        })
        .expect("expired form");
    lock_store(&rig.store)
        .create_pending_action(&NewPendingAction {
            attachments: Vec::new(),
            key: "a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2".to_owned(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id: CHAT_ID,
            from_id: OWNER_ID,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: Some(952),
            permission: None,
            form_id: Some("frm_expired_present".to_owned()),
            created_at: now - 500,
            expires_at: now - 100,
        })
        .expect("expired form action");
    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_expired_present",
            &session_id,
            "shell",
            &["echo expired"],
            &["echo *"],
        )],
        &[form_list_item(
            "frm_expired_present",
            &session_id,
            "Expired present form",
            json!([form_field(
                "q0",
                "Pick",
                None,
                form_options(&[("Alpha", "Alpha", None)]),
                false,
            )]),
            None,
        )],
    );

    rig.dialogue.reconcile().await.expect("reconcile");
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].path(),
        format!("/api/session/{session_id}/permission/per_expired_present/reply")
    );
    assert_eq!(replies[0].json(), json!({ "decision": "reject" }));
    let cancels = rig.opencode.form_cancel_requests();
    assert_eq!(cancels.len(), 1);
    assert_eq!(
        response_query_value(&cancels[0].target, "message").as_deref(),
        Some(FORM_EXPIRED_CANCEL_MESSAGE)
    );
    assert_eq!(
        form_pending(&rig, "frm_expired_present").status,
        FormStatus::Cancelled
    );
    assert!(permission_pending(&rig, key).consumed_at.is_some());
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PERMISSION_EXPIRED_NOTICE)
    );
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_EXPIRED_NOTICE)
    );
}

#[tokio::test]
async fn reconcile_confirmation_logs_include_no_content_or_keys() {
    let capture = LogCapture::start();
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("first")).await;
    let session_id = rig.session().expect("session");
    rig.opencode.set_active_sessions(&[session_id.as_str()]);
    let secret_command = "SECRET_RECONCILE_COMMAND";
    let secret_form_title = "SECRET_RECONCILE_FORM_TITLE";
    let secret_field = "SECRET_RECONCILE_FIELD_TEXT";
    set_pending_confirmations(
        &rig,
        &session_id,
        &[permission_list_item(
            "per_reconcile_log",
            &session_id,
            "shell",
            &[secret_command],
            &[secret_command],
        )],
        &[form_list_item(
            "frm_reconcile_log",
            &session_id,
            secret_form_title,
            json!([form_field(
                "q0",
                secret_field,
                Some(secret_field),
                json!([]),
                true,
            )]),
            None,
        )],
    );
    rig.dialogue.reconcile().await.expect("create reconcile");
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 2);
    let permission_key = button_data(&keyboards[0]["reply_markup"], PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po")
        .to_owned();
    let form_key = form_cancel_key(&keyboards[1]["reply_markup"]);

    // Now the server reports nothing pending: local actions are cleared.
    set_pending_confirmations(&rig, &session_id, &[], &[]);
    rig.dialogue
        .reconcile()
        .await
        .expect("invalidate reconcile");

    // Then a fetch failure exercises the fail-safe logging path.
    rig.opencode.fail_permission_list(&session_id, 500);
    rig.dialogue.reconcile().await.expect("error reconcile");

    let logs = capture.contents();
    assert!(
        logs.contains("stale local permission actions cleared"),
        "{logs}"
    );
    assert!(logs.contains("stale local forms cleared"), "{logs}");
    assert!(
        logs.contains("OpenCode confirmation query failed"),
        "{logs}"
    );
    for secret in [
        secret_command,
        secret_form_title,
        secret_field,
        permission_key.as_str(),
        form_key.as_str(),
        TEST_OPENCODE_PASSWORD,
    ] {
        assert!(!logs.contains(secret), "log leaked secret {secret}: {logs}");
    }
}

const IMAGE_FILE_ID: &str = "SECRET_FILE_ID_IMAGE";
const IMAGE_FILENAME: &str = "SECRET_FILENAME.png";
const IMAGE_CAPTION: &str = "SECRET_CAPTION_TEXT";

fn jpeg_bytes() -> Vec<u8> {
    vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, 1, 2, 3, 4, 5, 6]
}

fn png_bytes() -> Vec<u8> {
    vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 5, 6,
    ]
}

fn webp_bytes() -> Vec<u8> {
    let mut bytes = b"RIFF\x20\x00\x00\x00WEBP".to_vec();
    bytes.extend_from_slice(&[1, 2, 3, 4, 5, 6]);
    bytes
}

fn image_bytes_for(mime: ImageMime) -> Vec<u8> {
    match mime {
        ImageMime::Jpeg => jpeg_bytes(),
        ImageMime::Png => png_bytes(),
        ImageMime::WebP => webp_bytes(),
    }
}

fn image_attachment_for(
    file_id: &str,
    mime: ImageMime,
    bytes: &[u8],
    file_name: Option<&str>,
) -> ImageAttachment {
    ImageAttachment {
        file_id: file_id.to_owned(),
        mime,
        file_size: Some(bytes.len() as u64),
        file_name: file_name.map(str::to_owned),
    }
}

fn accepted_image_dated(
    update_id: i64,
    text: Option<&str>,
    attachment: &ImageAttachment,
    message_date: i64,
) -> AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(OWNER_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date,
        attachment: Some(MessageAttachment::Image(attachment.clone())),
    };
    match admit_update(&update, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("image update must be accepted: {reason}"),
    }
}

fn accepted_image(
    update_id: i64,
    text: Option<&str>,
    attachment: &ImageAttachment,
) -> AcceptedUpdate {
    accepted_image_dated(update_id, text, attachment, unix_now_secs())
}

fn pdf_bytes() -> Vec<u8> {
    b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n%%EOF\n".to_vec()
}

fn pdf_attachment_for(
    file_id: &str,
    file_size: Option<u64>,
    file_name: Option<&str>,
) -> PdfAttachment {
    PdfAttachment {
        file_id: file_id.to_owned(),
        file_size,
        file_name: file_name.map(str::to_owned),
    }
}

fn accepted_pdf_dated(
    update_id: i64,
    text: Option<&str>,
    attachment: &PdfAttachment,
    message_date: i64,
) -> AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(OWNER_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date,
        attachment: Some(MessageAttachment::Pdf(attachment.clone())),
    };
    match admit_update(&update, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("pdf update must be accepted: {reason}"),
    }
}

fn accepted_pdf(update_id: i64, text: Option<&str>, attachment: &PdfAttachment) -> AcceptedUpdate {
    accepted_pdf_dated(update_id, text, attachment, unix_now_secs())
}

fn assert_pdf_prompt_request(
    request: &crate::test_support::MockRequest,
    session_id: &str,
    base_text: &str,
    extracted_text: &str,
) {
    assert_eq!(request.target, format!("/api/session/{session_id}/prompt"));
    let body = request.json();
    let expected = format!(
        "{base_text}\n\n{PDF_TEXT_BEGIN_DELIMITER}\n{extracted_text}\n{PDF_TEXT_END_DELIMITER}\n{TELEGRAM_ORIGIN_MARKER}"
    );
    assert_eq!(body["text"], json!(expected));
    assert_eq!(body["delivery"], json!("queue"));
    assert_eq!(body["resume"], json!(true));
    assert!(body["id"].as_str().is_some_and(|id| id.starts_with("msg_")));
    assert!(
        body.get("files").is_none(),
        "PDF prompts must never include files: {body}"
    );
    let text = body["text"].as_str().expect("text");
    assert!(!text.contains("data:application/pdf"), "{text}");
    assert!(!text.contains("base64,"), "{text}");
}

fn accepted_unsupported_dated(
    update_id: i64,
    text: Option<&str>,
    message_date: i64,
) -> AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(OWNER_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date,
        attachment: Some(MessageAttachment::Unsupported),
    };
    match admit_update(&update, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => {
            panic!("unsupported media update must be accepted: {reason}")
        }
    }
}

async fn dispatch_accepted(rig: &DialogueRig, accepted: &AcceptedUpdate) {
    rig.dialogue
        .handle_update(accepted)
        .await
        .expect("handle update");
    rig.drain_outbox().await;
}

fn assert_image_prompt_request(
    request: &crate::test_support::MockRequest,
    session_id: &str,
    text: &str,
    mime: ImageMime,
    bytes: &[u8],
) {
    assert_eq!(request.target, format!("/api/session/{session_id}/prompt"));
    let body = request.json();
    assert_eq!(
        body["text"],
        json!(format!("{text}\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(body["delivery"], json!("queue"));
    assert_eq!(body["resume"], json!(true));
    let id = body["id"].as_str().expect("prompt id");
    assert!(id.starts_with("msg_"), "{id}");
    assert_eq!(
        body["files"],
        json!([{
            "uri": format!("data:{};base64,{}", mime.as_str(), STANDARD.encode(bytes)),
            "name": format!("image.{}", mime.extension()),
        }])
    );
}

#[tokio::test]
async fn photo_with_caption_downloads_validates_and_posts_files_data_url_once() {
    let rig = DialogueRig::new().await;
    let bytes = jpeg_bytes();
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Jpeg, &bytes, None);
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "photos/secret_photo.jpg", bytes.clone());

    let accepted = accepted_image(100, Some("describe this screenshot"), &attachment);
    dispatch_accepted(&rig, &accepted).await;

    let get_file = rig.telegram.get_file_requests();
    assert_eq!(get_file.len(), 1);
    assert_eq!(get_file[0].json(), json!({ "file_id": IMAGE_FILE_ID }));
    let downloads = rig.telegram.file_download_requests();
    assert_eq!(downloads.len(), 1);
    assert_eq!(
        downloads[0].target,
        "/file/bottest-token/photos/secret_photo.jpg"
    );
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    let session_id = rig.session().expect("session");
    assert_image_prompt_request(
        &prompts[0],
        &session_id,
        "describe this screenshot",
        ImageMime::Jpeg,
        &bytes,
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.active_runs().len(), 1);
    assert!(rig.telegram.sent_non_marker_texts().is_empty());
}

#[tokio::test]
async fn image_documents_png_webp_use_fallback_and_ignore_slash_captions() {
    let rig = DialogueRig::new().await;
    let png = png_bytes();
    let png_attachment =
        image_attachment_for("png-file", ImageMime::Png, &png, Some(IMAGE_FILENAME));
    rig.telegram
        .set_image_file("png-file", "documents/secret.png", png.clone());
    dispatch_accepted(&rig, &accepted_image(110, None, &png_attachment)).await;
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_image_prompt_request(
        &prompts[0],
        &session_id,
        IMAGE_PROMPT_FALLBACK_TEXT,
        ImageMime::Png,
        &png,
    );
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert!(
        lock_store(&rig.store)
            .transition_run(1, RunStatus::Done, unix_now_secs() + 1_000)
            .expect("finish first image run")
    );

    // Whitespace-only caption uses the fallback as well.
    let webp = webp_bytes();
    let webp_attachment = image_attachment_for("webp-file", ImageMime::WebP, &webp, None);
    rig.telegram
        .set_image_file("webp-file", "documents/secret.webp", webp.clone());
    dispatch_accepted(&rig, &accepted_image(111, Some("   "), &webp_attachment)).await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_image_prompt_request(
        &prompts[1],
        &session_id,
        IMAGE_PROMPT_FALLBACK_TEXT,
        ImageMime::WebP,
        &webp,
    );
    assert!(
        lock_store(&rig.store)
            .transition_run(2, RunStatus::Done, unix_now_secs() + 1_000)
            .expect("finish second image run")
    );

    // A slash-looking caption is prompt text, never an executed command.
    let jpeg = jpeg_bytes();
    let jpeg_attachment = image_attachment_for("jpeg-file", ImageMime::Jpeg, &jpeg, None);
    rig.telegram
        .set_image_file("jpeg-file", "photos/secret.jpg", jpeg.clone());
    dispatch_accepted(
        &rig,
        &accepted_image(112, Some("/new not a command"), &jpeg_attachment),
    )
    .await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 3);
    assert_image_prompt_request(
        &prompts[2],
        &session_id,
        "/new not a command",
        ImageMime::Jpeg,
        &jpeg,
    );
    assert_eq!(
        rig.opencode.session_create_requests().len(),
        1,
        "slash caption must not create a new session"
    );
    assert!(
        !rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == NEW_SESSION_REPLY || text == UNKNOWN_COMMAND_REPLY)
    );
}

#[tokio::test]
async fn oversized_image_metadata_is_refused_without_download_or_session() {
    let rig = DialogueRig::new().await;
    let bytes = png_bytes();
    let mut attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, None);
    attachment.file_size = Some(MAX_IMAGE_ATTACHMENT_BYTES + 1);
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "photos/big.png", bytes.clone());
    dispatch_accepted(&rig, &accepted_image(120, Some("too big"), &attachment)).await;

    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![IMAGE_TOO_LARGE_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);

    // Oversized size reported by getFile also refuses before downloading.
    let rig = DialogueRig::new().await;
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, None);
    rig.telegram.set_get_file_result(
        IMAGE_FILE_ID,
        json!({
            "file_path": "photos/reported_big.png",
            "file_size": MAX_IMAGE_ATTACHMENT_BYTES + 1
        }),
    );
    rig.telegram
        .set_file_download("photos/reported_big.png", bytes.clone());
    dispatch_accepted(&rig, &accepted_image(121, Some("too big"), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![IMAGE_TOO_LARGE_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn unsupported_media_marker_is_refused_without_download_backend_or_command() {
    let rig = DialogueRig::new().await;
    dispatch_accepted(
        &rig,
        &accepted_unsupported_dated(130, Some("/new caption"), unix_now_secs()),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
    assert!(rig.telegram.keyboard_messages().is_empty());

    // Stale unsupported media is refused immediately without a stale confirmation.
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let stale_rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    dispatch_accepted(
        &stale_rig,
        &accepted_unsupported_dated(131, Some("stale /new"), base - 1_000),
    )
    .await;
    assert_eq!(
        stale_rig.telegram.sent_non_marker_texts(),
        vec![ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY.to_owned()]
    );
    assert!(stale_rig.telegram.keyboard_messages().is_empty());
    assert!(
        lock_store(&stale_rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("stale actions")
            .is_empty()
    );
    assert!(stale_rig.opencode.requests().is_empty());
    assert!(stale_rig.telegram.get_file_requests().is_empty());
    assert!(stale_rig.telegram.file_download_requests().is_empty());
}

#[tokio::test]
async fn mismatched_unknown_or_truncated_magic_is_refused_without_prompt_or_retry() {
    let cases: Vec<(ImageMime, Vec<u8>)> = vec![
        (ImageMime::Jpeg, png_bytes()),
        (ImageMime::Png, b"GIF89a-not-an-image".to_vec()),
        (ImageMime::WebP, vec![0xFF, 0xD8]),
    ];
    for (index, (expected_mime, downloaded)) in cases.into_iter().enumerate() {
        let rig = DialogueRig::new().await;
        let attachment = image_attachment_for(
            IMAGE_FILE_ID,
            expected_mime,
            &image_bytes_for(expected_mime),
            None,
        );
        rig.telegram
            .set_image_file(IMAGE_FILE_ID, "photos/mismatch.bin", downloaded);
        dispatch_accepted(
            &rig,
            &accepted_image(140 + index as i64, Some("bad magic"), &attachment),
        )
        .await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![IMAGE_INVALID_REPLY.to_owned()]
        );
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert!(rig.opencode.prompt_requests().is_empty());
        assert!(rig.active_runs().is_empty());
        // No automatic retry/redownload.
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
    }
}

#[tokio::test]
async fn download_and_getfile_failures_refuse_safely_without_prompt_or_retry() {
    // getFile API failure.
    let rig = DialogueRig::new().await;
    let bytes = jpeg_bytes();
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Jpeg, &bytes, None);
    rig.telegram
        .fail_next_get_file(500, "internal test-token SECRET_FILE_ID_IMAGE error");
    dispatch_accepted(&rig, &accepted_image(150, Some("caption"), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![IMAGE_DOWNLOAD_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());

    // HTTP download failure.
    let rig = DialogueRig::new().await;
    rig.telegram.set_get_file_result(
        IMAGE_FILE_ID,
        json!({ "file_path": "photos/fail.jpg", "file_size": bytes.len() }),
    );
    rig.telegram.fail_next_download(404);
    dispatch_accepted(&rig, &accepted_image(151, Some("caption"), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![IMAGE_DOWNLOAD_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());

    // Empty download body.
    let rig = DialogueRig::new().await;
    rig.telegram.set_get_file_result(
        IMAGE_FILE_ID,
        json!({ "file_path": "photos/empty.jpg", "file_size": bytes.len() }),
    );
    rig.telegram
        .set_file_download("photos/empty.jpg", Vec::new());
    dispatch_accepted(&rig, &accepted_image(152, Some("caption"), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![IMAGE_DOWNLOAD_FAILED_REPLY.to_owned()]
    );
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());

    // getFile returning an unsafe path is rejected before any download.
    let rig = DialogueRig::new().await;
    rig.telegram.set_get_file_result(
        IMAGE_FILE_ID,
        json!({ "file_path": "/etc/passwd", "file_size": bytes.len() }),
    );
    dispatch_accepted(&rig, &accepted_image(153, Some("caption"), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![IMAGE_DOWNLOAD_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn image_prompt_failure_marks_run_failed_without_retry_and_releases_in_flight() {
    let rig = DialogueRig::new().await;
    let bytes = png_bytes();
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, None);
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "documents/image.png", bytes.clone());
    rig.opencode.fail_prompt(500);
    dispatch_accepted(
        &rig,
        &accepted_image(160, Some("failing image"), &attachment),
    )
    .await;

    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PROMPT_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);

    // In-flight state was released: a later text prompt can start a new run.
    rig.opencode.allow_prompt();
    rig.handle(161, Some("text after image failure")).await;
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(
        rig.opencode.prompt_requests()[1].json()["text"],
        json!(format!(
            "text after image failure\n{TELEGRAM_ORIGIN_MARKER}"
        ))
    );
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.run(1).status, RunStatus::Failed);
}

#[tokio::test]
async fn image_paths_log_only_static_fields_without_file_id_name_caption_base64_or_token() {
    let capture = LogCapture::start();
    let rig = DialogueRig::new().await;
    let bytes = jpeg_bytes();
    let attachment =
        image_attachment_for(IMAGE_FILE_ID, ImageMime::Jpeg, &bytes, Some(IMAGE_FILENAME));
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "photos/secret_path.jpg", bytes.clone());
    dispatch_accepted(&rig, &accepted_image(170, Some(IMAGE_CAPTION), &attachment)).await;
    let logs = capture.contents();
    assert!(
        logs.contains("image attachment downloaded and validated"),
        "{logs}"
    );
    assert!(logs.contains("image prompt accepted by OpenCode"), "{logs}");
    let encoded = STANDARD.encode(&bytes);

    let failure_rig = DialogueRig::new().await;
    failure_rig
        .telegram
        .fail_next_get_file(500, "internal test-token SECRET_FILE_ID_IMAGE error");
    dispatch_accepted(
        &failure_rig,
        &accepted_image(171, Some(IMAGE_CAPTION), &attachment),
    )
    .await;
    let logs = capture.contents();
    assert!(logs.contains("image getFile failed"), "{logs}");
    assert!(logs.contains("error_kind=\"api\""), "{logs}");
    for secret in [
        IMAGE_FILE_ID,
        IMAGE_FILENAME,
        IMAGE_CAPTION,
        "secret_path.jpg",
        "test-token",
        encoded.as_str(),
        "data:image/",
    ] {
        assert!(
            !logs.contains(secret),
            "secret leaked in logs: {secret}\n{logs}"
        );
    }
}

#[tokio::test]
async fn stale_image_with_caption_requires_confirmation_and_sends_once() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let bytes = png_bytes();
    let attachment =
        image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, Some(IMAGE_FILENAME));
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "documents/stale.png", bytes.clone());
    let caption = "stale <caption> & image /new";
    dispatch_accepted(
        &rig,
        &accepted_image_dated(180, Some(caption), &attachment, base - 1_000),
    )
    .await;

    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["parse_mode"], json!("HTML"));
    let html = keyboards[0]["text"].as_str().expect("confirmation html");
    assert!(
        html.contains("stale &lt;caption&gt; &amp; image /new"),
        "{html}"
    );
    assert!(
        html.contains(&format!("Image: {}", attachment.metadata_summary())),
        "{html}"
    );
    assert!(!html.contains(IMAGE_FILE_ID), "{html}");
    assert!(!html.contains(IMAGE_FILENAME), "{html}");
    let key = stale_key(&keyboards[0]["reply_markup"]);
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(pending.prompt_text, caption);
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Image(attachment.clone())]
    );
    assert_eq!(pending.consumed_at, None);
    let debug = format!("{pending:?}");
    assert!(!debug.contains(IMAGE_FILE_ID), "{debug}");
    assert!(!debug.contains(IMAGE_FILENAME), "{debug}");
    assert!(!debug.contains(caption), "{debug}");

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale image");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_image_prompt_request(&prompts[0], &session_id, caption, ImageMime::Png, &bytes);
    assert_eq!(rig.active_runs().len(), 1);
    assert_edit_removed_keyboard(&rig, CHAT_ID, pending.message_id.expect("message id")).await;

    // Replayed callback cannot execute or download a second time.
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("replayed confirm");
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn stale_captionless_image_uses_placeholder_and_fallback_prompt() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let bytes = png_bytes();
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, None);
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "documents/stale.png", bytes.clone());
    dispatch_accepted(
        &rig,
        &accepted_image_dated(181, None, &attachment, base - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let html = rig.telegram.keyboard_messages()[0]["text"]
        .as_str()
        .expect("html")
        .to_owned();
    assert!(html.contains(STALE_IMAGE_PLACEHOLDER), "{html}");
    assert!(html.contains("Image: image/png"), "{html}");
    assert!(!html.contains(IMAGE_FILE_ID), "{html}");
    let key = stale_key(&keyboard);
    assert_eq!(permission_pending(&rig, &key).prompt_text, "");
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm captionless image");
    rig.drain_outbox().await;
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_image_prompt_request(
        &prompts[0],
        &session_id,
        IMAGE_PROMPT_FALLBACK_TEXT,
        ImageMime::Png,
        &bytes,
    );
}

#[tokio::test]
async fn stale_long_image_caption_sends_full_document_before_buttons_and_discard_does_not_run() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let bytes = png_bytes();
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, None);
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "documents/stale.png", bytes.clone());
    let long_caption = "L<&>".repeat(1_200);
    dispatch_accepted(
        &rig,
        &accepted_image_dated(182, Some(&long_caption), &attachment, base - 1_000),
    )
    .await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert!(
        documents[0]
            .filename
            .starts_with(STALE_MESSAGE_DOCUMENT_PREFIX),
        "{}",
        documents[0].filename
    );
    let expected_document = format!(
        "{long_caption}\n\nImage: {}\n",
        attachment.metadata_summary()
    );
    assert_eq!(documents[0].bytes, expected_document.as_bytes());
    assert_eq!(
        documents[0].caption.as_deref(),
        Some(STALE_MESSAGE_DOCUMENT_CAPTION)
    );
    assert!(!documents[0].filename.contains(IMAGE_FILENAME));
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["text"], json!(STALE_MESSAGE_DOCUMENT_PROMPT));
    let key = stale_key(&keyboards[0]["reply_markup"]);
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.prompt_text, long_caption);
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Image(attachment)]
    );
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

    let discard = accepted_callback(CallbackAction::StaleMessageDiscard, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard stale image");
    rig.drain_outbox().await;
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_STALE_DISCARDED_REPLY)
    );
    assert!(permission_pending(&rig, &key).consumed_at.is_some());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert_edit_removed_keyboard(&rig, CHAT_ID, pending.message_id.expect("message id")).await;
}

#[tokio::test]
async fn stale_image_expiry_discards_without_download_and_confirm_fails_safely() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    let bytes = png_bytes();
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, None);
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "documents/stale.png", bytes.clone());
    dispatch_accepted(
        &rig,
        &accepted_image_dated(183, Some("stale expiry image"), &attachment, base - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    let message_id = permission_pending(&rig, &key)
        .message_id
        .expect("message id");
    clock.set(base + 300);
    let expired_confirm =
        accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&expired_confirm)
        .await
        .expect("expired confirm");
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    assert!(rig.opencode.requests().is_empty());
    rig.dialogue.reconcile().await.expect("reconcile expiry");
    rig.drain_outbox().await;
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base + 300));
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == STALE_MESSAGE_EXPIRED_NOTICE)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Confirmation after a download failure reports a safe refusal without a run.
    clock.set(base + 400);
    dispatch_accepted(
        &rig,
        &accepted_image_dated(184, Some("stale download fails"), &attachment, base - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    rig.telegram
        .fail_next_get_file(500, "internal test-token error");
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm failing image");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == IMAGE_DOWNLOAD_FAILED_REPLY)
    );
}

#[tokio::test]
async fn busy_image_queue_preserves_metadata_and_dispatches_once_after_run_finishes() {
    let rig = DialogueRig::new().await;
    rig.handle(30, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let bytes = png_bytes();
    let attachment = image_attachment_for("busy-png", ImageMime::Png, &bytes, Some("busy.png"));
    rig.telegram
        .set_image_file("busy-png", "documents/busy.png", bytes.clone());

    dispatch_accepted(
        &rig,
        &accepted_image(31, Some("busy image caption /new"), &attachment),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![BUSY_SESSION_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let queue_data = button_data(&keyboard, QUEUE_BUTTON_TEXT);
    let key = queue_data
        .strip_prefix("q:")
        .expect("queue key prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Image(attachment.clone())]
    );
    assert_eq!(pending.prompt_text, "busy image caption /new");

    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue image callback");
    rig.drain_outbox().await;
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_QUEUED_REPLY)
    );
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].attachments,
        vec![MediaAttachment::Image(attachment)]
    );
    assert_eq!(queued[0].prompt_text, "busy image caption /new");
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    // Completing the active run dispatches the queued image once.
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[1].json()["id"],
        json!(queued[0].prompt_message_id.clone())
    );
    assert_image_prompt_request(
        &prompts[1],
        &session_id,
        "busy image caption /new",
        ImageMime::Png,
        &bytes,
    );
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
async fn busy_image_interrupt_preserves_metadata_and_dispatches_once_after_interrupt() {
    let rig = DialogueRig::new().await;
    rig.handle(40, Some("slow first")).await;
    let session_id = rig.session().expect("session");
    let bytes = jpeg_bytes();
    let attachment = image_attachment_for("busy-jpeg", ImageMime::Jpeg, &bytes, None);
    rig.telegram
        .set_image_file("busy-jpeg", "photos/busy.jpg", bytes.clone());
    dispatch_accepted(&rig, &accepted_image(41, Some("urgent image"), &attachment)).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let interrupt_data = button_data(&keyboard, INTERRUPT_BUTTON_TEXT);
    let key = interrupt_data
        .strip_prefix("x:")
        .expect("interrupt key prefix")
        .to_owned();
    let interrupt = accepted_callback(CallbackAction::InterruptAndSend, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&interrupt)
        .await
        .expect("interrupt image callback");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_INTERRUPTING_REPLY)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].priority, 1);
    assert_eq!(
        queued[0].attachments,
        vec![MediaAttachment::Image(attachment)]
    );

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_image_prompt_request(
        &prompts[1],
        &session_id,
        "urgent image",
        ImageMime::Jpeg,
        &bytes,
    );
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
}

#[tokio::test]
async fn queued_image_preparation_failure_fails_run_notifies_and_never_retries() {
    let rig = DialogueRig::new().await;
    rig.handle(50, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let bytes = png_bytes();
    let attachment = image_attachment_for("queued-bad", ImageMime::Png, &bytes, None);
    // Configure mismatched bytes: expected PNG but download is a GIF.
    rig.telegram
        .set_image_file("queued-bad", "documents/queued.png", b"GIF89a".to_vec());
    dispatch_accepted(
        &rig,
        &accepted_image(51, Some("queued bad image"), &attachment),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let queue_data = button_data(&keyboard, QUEUE_BUTTON_TEXT);
    let key = queue_data
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue image");
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.opencode.prompt_requests().len() == 1);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.run(2).status, RunStatus::Failed);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == IMAGE_INVALID_REPLY)
    );
    assert!(
        lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queued")
            .is_empty()
    );

    // In-flight was released; the next text message starts a new run.
    rig.handle(52, Some("after failed queued image")).await;
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(rig.active_runs().len(), 1);
    assert!(rig.telegram.get_file_requests().len() == 1);
}

#[tokio::test]
async fn image_messages_bypass_form_text_routing() {
    let rig = DialogueRig::new().await;
    rig.handle(60, Some("first")).await;
    let session_id = rig.session().expect("session");
    let fields = json!([form_field(
        "q0",
        "Describe",
        Some("Type anything"),
        json!([]),
        true
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_image_bypass",
            &session_id,
            "Form waiting",
            fields,
        ))
        .await
        .expect("form created");
    let bytes = png_bytes();
    let attachment = image_attachment_for(IMAGE_FILE_ID, ImageMime::Png, &bytes, None);
    rig.telegram
        .set_image_file(IMAGE_FILE_ID, "documents/form_bypass.png", bytes.clone());
    dispatch_accepted(
        &rig,
        &accepted_image(61, Some("image caption not a form answer"), &attachment),
    )
    .await;

    // The image does not answer the free-text form field; because the run is
    // active it goes through the normal busy Queue/Interrupt path.
    assert!(rig.opencode.form_reply_requests().is_empty());
    assert!(rig.opencode.form_cancel_requests().is_empty());
    let form = form_pending(&rig, "frm_image_bypass");
    assert_eq!(form.status, FormStatus::Active);
    assert_eq!(form.current_field, 0);
    assert!(form.answers.is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Image(attachment)]
    );
    assert_eq!(pending.prompt_text, "image caption not a form answer");
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

fn accepted_album_dated(
    update_id: i64,
    text: Option<&str>,
    attachments: &[ImageAttachment],
    message_date: i64,
) -> AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        message_id: Some(update_id),
        media_group_id: Some("test_album_group".to_owned()),
        from_id: Some(OWNER_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date,
        attachment: Some(MessageAttachment::Album(attachments.to_vec())),
    };
    match admit_update(&update, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("album update must be accepted: {reason}"),
    }
}

fn accepted_album(
    update_id: i64,
    text: Option<&str>,
    attachments: &[ImageAttachment],
) -> AcceptedUpdate {
    accepted_album_dated(update_id, text, attachments, unix_now_secs())
}

fn assert_album_prompt_request(
    request: &crate::test_support::MockRequest,
    session_id: &str,
    text: &str,
    attachments: &[(ImageMime, Vec<u8>)],
) {
    assert_eq!(request.target, format!("/api/session/{session_id}/prompt"));
    let body = request.json();
    assert_eq!(
        body["text"],
        json!(format!("{text}\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(body["delivery"], json!("queue"));
    assert_eq!(body["resume"], json!(true));
    let id = body["id"].as_str().expect("prompt id");
    assert!(id.starts_with("msg_"), "{id}");
    let expected_files: Vec<Value> = attachments
        .iter()
        .enumerate()
        .map(|(index, (mime, bytes))| {
            json!({
                "uri": format!("data:{};base64,{}", mime.as_str(), STANDARD.encode(bytes)),
                "name": format!("image-{}.{}", index + 1, mime.extension()),
            })
        })
        .collect();
    assert_eq!(body["files"], json!(expected_files));
}

#[tokio::test]
async fn album_fresh_downloads_all_ordered_and_posts_one_numbered_prompt() {
    let rig = DialogueRig::new().await;
    let png = png_bytes();
    let jpeg = jpeg_bytes();
    let first = image_attachment_for("album-png-secret", ImageMime::Png, &png, Some("secret.png"));
    let second = image_attachment_for(
        "album-jpeg-secret",
        ImageMime::Jpeg,
        &jpeg,
        Some("secret.jpg"),
    );
    rig.telegram
        .set_image_file("album-png-secret", "documents/a.png", png.clone());
    rig.telegram
        .set_image_file("album-jpeg-secret", "photos/b.jpg", jpeg.clone());
    dispatch_accepted(
        &rig,
        &accepted_album(900, Some("describe both images"), &[first, second]),
    )
    .await;
    assert_eq!(rig.telegram.get_file_requests().len(), 2);
    assert_eq!(rig.telegram.file_download_requests().len(), 2);
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_album_prompt_request(
        &prompts[0],
        &session_id,
        "describe both images",
        &[(ImageMime::Png, png), (ImageMime::Jpeg, jpeg)],
    );
    assert_eq!(rig.active_runs().len(), 1);
    assert!(rig.telegram.sent_non_marker_texts().is_empty());
}

#[tokio::test]
async fn stale_album_confirm_shows_caption_metadata_and_sends_once() {
    let capture = LogCapture::start();
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let png = png_bytes();
    let jpeg = jpeg_bytes();
    let first = image_attachment_for(
        "stale-album-secret-1",
        ImageMime::Png,
        &png,
        Some("private-first.png"),
    );
    let second = image_attachment_for(
        "stale-album-secret-2",
        ImageMime::Jpeg,
        &jpeg,
        Some("private-second.jpg"),
    );
    rig.telegram
        .set_image_file("stale-album-secret-1", "documents/one.png", png.clone());
    rig.telegram
        .set_image_file("stale-album-secret-2", "photos/two.jpg", jpeg.clone());
    let caption = "stale <album> caption & /new";
    dispatch_accepted(
        &rig,
        &accepted_album_dated(
            901,
            Some(caption),
            &[first.clone(), second.clone()],
            base - 1_000,
        ),
    )
    .await;

    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    let html = keyboards[0]["text"].as_str().expect("confirmation html");
    assert!(
        html.contains("stale &lt;album&gt; caption &amp; /new"),
        "{html}"
    );
    assert!(html.contains("Image 1: image/png"), "{html}");
    assert!(html.contains("Image 2: image/jpeg"), "{html}");
    assert!(html.contains(&first.metadata_summary()), "{html}");
    assert!(html.contains(&second.metadata_summary()), "{html}");
    assert!(!html.contains("stale-album-secret-1"), "{html}");
    assert!(!html.contains("private-first.png"), "{html}");
    let key = stale_key(&keyboards[0]["reply_markup"]);
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(pending.prompt_text, caption);
    assert_eq!(
        pending.attachments,
        vec![
            MediaAttachment::Image(first.clone()),
            MediaAttachment::Image(second.clone())
        ]
    );
    let debug = format!("{pending:?}");
    assert!(!debug.contains("stale-album-secret-1"), "{debug}");
    assert!(!debug.contains("private-first.png"), "{debug}");
    assert!(!debug.contains(caption), "{debug}");

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale album");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.get_file_requests().len(), 2);
    assert_eq!(rig.telegram.file_download_requests().len(), 2);
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_album_prompt_request(
        &prompts[0],
        &session_id,
        caption,
        &[
            (ImageMime::Png, png.clone()),
            (ImageMime::Jpeg, jpeg.clone()),
        ],
    );
    assert_eq!(rig.active_runs().len(), 1);

    // Replayed confirm never downloads or prompts a second time.
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("replayed confirm");
    assert_eq!(rig.telegram.file_download_requests().len(), 2);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    let logs = capture.contents();
    for secret in [
        "stale-album-secret-1",
        "stale-album-secret-2",
        "private-first.png",
        "private-second.jpg",
        caption,
        STANDARD.encode(&png).as_str(),
        STANDARD.encode(&jpeg).as_str(),
        TEST_TELEGRAM_TOKEN,
    ] {
        assert!(
            !logs.contains(secret),
            "secret leaked in logs: {secret}\n{logs}"
        );
    }
}

#[tokio::test]
async fn stale_captionless_album_placeholder_discard_and_expiry_never_download() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    let png = png_bytes();
    let jpeg = jpeg_bytes();
    let attachments = [
        image_attachment_for("stale-cap-1", ImageMime::Png, &png, None),
        image_attachment_for("stale-cap-2", ImageMime::Jpeg, &jpeg, None),
    ];
    dispatch_accepted(
        &rig,
        &accepted_album_dated(902, None, &attachments, base - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let html = rig.telegram.keyboard_messages()[0]["text"]
        .as_str()
        .expect("html")
        .to_owned();
    assert!(html.contains("(image album, 2 images)"), "{html}");
    assert!(html.contains("Image 1: image/png"), "{html}");
    assert!(html.contains("Image 2: image/jpeg"), "{html}");
    assert!(!html.contains("stale-cap-1"), "{html}");
    let key = stale_key(&keyboard);
    assert_eq!(permission_pending(&rig, &key).prompt_text, "");
    let discard = accepted_callback(CallbackAction::StaleMessageDiscard, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard stale album");
    rig.drain_outbox().await;
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_STALE_DISCARDED_REPLY)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Expiry never downloads either.
    clock.set(base + 400);
    dispatch_accepted(
        &rig,
        &accepted_album_dated(903, Some("expiring album"), &attachments, base - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    let message_id = permission_pending(&rig, &key)
        .message_id
        .expect("message id");
    clock.set(base + 700);
    let expired_confirm =
        accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&expired_confirm)
        .await
        .expect("expired confirm");
    rig.dialogue.reconcile().await.expect("reconcile expiry");
    rig.drain_outbox().await;
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base + 700));
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Send anyway for a captionless album uses plural fallback and numeric names.
    clock.set(base + 800);
    dispatch_accepted(
        &rig,
        &accepted_album_dated(904, None, &attachments, base - 1_000),
    )
    .await;
    rig.telegram
        .set_image_file("stale-cap-1", "documents/cap1.png", png.clone());
    rig.telegram
        .set_image_file("stale-cap-2", "photos/cap2.jpg", jpeg.clone());
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm captionless album");
    rig.drain_outbox().await;
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_album_prompt_request(
        &prompts[0],
        &session_id,
        ALBUM_PROMPT_FALLBACK_TEXT,
        &[(ImageMime::Png, png), (ImageMime::Jpeg, jpeg)],
    );
}

#[tokio::test]
async fn stale_long_album_caption_uses_document_before_buttons_and_confirm_failure_is_static() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let png = png_bytes();
    let jpeg = jpeg_bytes();
    let attachments = [
        image_attachment_for("long-album-1", ImageMime::Png, &png, None),
        image_attachment_for("long-album-2", ImageMime::Jpeg, &jpeg, None),
    ];
    let long_caption = "L<&>".repeat(1_200);
    dispatch_accepted(
        &rig,
        &accepted_album_dated(905, Some(&long_caption), &attachments, base - 1_000),
    )
    .await;
    assert!(rig.telegram.get_file_requests().is_empty());
    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert!(
        documents[0]
            .filename
            .starts_with(STALE_MESSAGE_DOCUMENT_PREFIX)
    );
    let body = String::from_utf8(documents[0].bytes.clone()).expect("document utf8");
    assert!(body.contains(&long_caption), "{body}");
    assert!(body.contains("Image 1: image/png"), "{body}");
    assert!(body.contains("Image 2: image/jpeg"), "{body}");
    assert!(!body.contains("long-album-1"), "{body}");
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["text"], json!(STALE_MESSAGE_DOCUMENT_PROMPT));
    let key = stale_key(&keyboards[0]["reply_markup"]);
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

    rig.telegram
        .fail_next_get_file(500, "internal test-token error");
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm failing stale album");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == IMAGE_DOWNLOAD_FAILED_REPLY)
    );
}

#[tokio::test]
async fn busy_album_queue_and_interrupt_store_metadata_and_dispatch_once() {
    // Queue path.
    let rig = DialogueRig::new().await;
    rig.handle(910, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let png = png_bytes();
    let jpeg = jpeg_bytes();
    let attachments = [
        image_attachment_for("busy-album-1", ImageMime::Png, &png, Some("busy1.png")),
        image_attachment_for("busy-album-2", ImageMime::Jpeg, &jpeg, Some("busy2.jpg")),
    ];
    rig.telegram
        .set_image_file("busy-album-1", "documents/busy1.png", png.clone());
    rig.telegram
        .set_image_file("busy-album-2", "photos/busy2.jpg", jpeg.clone());
    dispatch_accepted(
        &rig,
        &accepted_album(911, Some("busy album caption /new"), &attachments),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![BUSY_SESSION_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.prompt_text, "busy album caption /new");
    assert_eq!(
        pending.attachments,
        vec![
            MediaAttachment::Image(attachments[0].clone()),
            MediaAttachment::Image(attachments[1].clone())
        ]
    );
    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue album");
    rig.drain_outbox().await;
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt_text, "busy album caption /new");
    assert_eq!(queued[0].attachments.len(), 2);
    assert!(rig.telegram.get_file_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.telegram.get_file_requests().len(), 2);
    assert_eq!(rig.telegram.file_download_requests().len(), 2);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_album_prompt_request(
        &prompts[1],
        &session_id,
        "busy album caption /new",
        &[(ImageMime::Png, png), (ImageMime::Jpeg, jpeg)],
    );
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.active_runs()[0].id, 2);

    // Interrupt path.
    let rig = DialogueRig::new().await;
    rig.handle(920, Some("slow first")).await;
    let session_id = rig.session().expect("session");
    let jpeg = jpeg_bytes();
    let png = png_bytes();
    let attachments = [
        image_attachment_for("interrupt-a", ImageMime::Jpeg, &jpeg, None),
        image_attachment_for("interrupt-b", ImageMime::Png, &png, None),
    ];
    rig.telegram
        .set_image_file("interrupt-a", "photos/interrupt-a.jpg", jpeg.clone());
    rig.telegram
        .set_image_file("interrupt-b", "documents/interrupt-b.png", png.clone());
    dispatch_accepted(
        &rig,
        &accepted_album(921, Some("interrupt album"), &attachments),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, INTERRUPT_BUTTON_TEXT)
        .strip_prefix("x:")
        .expect("interrupt prefix")
        .to_owned();
    let interrupt = accepted_callback(CallbackAction::InterruptAndSend, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&interrupt)
        .await
        .expect("interrupt album");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_INTERRUPTING_REPLY)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].priority, 1);
    assert_eq!(queued[0].attachments.len(), 2);
    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert_eq!(rig.telegram.get_file_requests().len(), 2);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_album_prompt_request(
        &prompts[1],
        &session_id,
        "interrupt album",
        &[(ImageMime::Jpeg, jpeg), (ImageMime::Png, png)],
    );
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.active_runs()[0].id, 2);
}

#[tokio::test]
async fn queued_album_preparation_failure_fails_run_notifies_and_never_retries() {
    let rig = DialogueRig::new().await;
    rig.handle(930, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let png = png_bytes();
    let jpeg = jpeg_bytes();
    let attachments = [
        image_attachment_for("queued-album-1", ImageMime::Png, &png, None),
        image_attachment_for("queued-album-2", ImageMime::Jpeg, &jpeg, None),
    ];
    rig.telegram
        .set_image_file("queued-album-1", "documents/q1.png", png.clone());
    rig.telegram
        .set_image_file("queued-album-2", "photos/q2.jpg", b"GIF89a".to_vec());
    dispatch_accepted(
        &rig,
        &accepted_album(931, Some("queued failing album"), &attachments),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue album");
    assert!(rig.telegram.get_file_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.run(2).status, RunStatus::Failed);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 2);
    assert_eq!(rig.telegram.file_download_requests().len(), 2);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == IMAGE_INVALID_REPLY)
    );
    assert!(
        lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queued")
            .is_empty()
    );
    // Released in-flight: next text starts a new run without retry.
    rig.handle(932, Some("after failed queued album")).await;
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(rig.telegram.get_file_requests().len(), 2);
    assert_eq!(rig.active_runs().len(), 1);
}

#[tokio::test]
async fn album_messages_bypass_form_text_routing() {
    let rig = DialogueRig::new().await;
    rig.handle(940, Some("first")).await;
    let session_id = rig.session().expect("session");
    let fields = json!([form_field(
        "q0",
        "Describe",
        Some("Type anything"),
        json!([]),
        true
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_album_bypass",
            &session_id,
            "Form waiting",
            fields,
        ))
        .await
        .expect("form created");
    let png = png_bytes();
    let jpeg = jpeg_bytes();
    let attachments = [
        image_attachment_for("form-album-1", ImageMime::Png, &png, None),
        image_attachment_for("form-album-2", ImageMime::Jpeg, &jpeg, None),
    ];
    dispatch_accepted(
        &rig,
        &accepted_album(941, Some("album caption not a form answer"), &attachments),
    )
    .await;
    assert!(rig.opencode.form_reply_requests().is_empty());
    assert!(rig.opencode.form_cancel_requests().is_empty());
    let form = form_pending(&rig, "frm_album_bypass");
    assert_eq!(form.status, FormStatus::Active);
    assert_eq!(form.current_field, 0);
    assert!(form.answers.is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(pending.attachments.len(), 2);
    assert_eq!(pending.prompt_text, "album caption not a form answer");
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
}

#[tokio::test]
async fn album_downloaded_total_over_30_mib_is_refused_atomically() {
    let rig = DialogueRig::new().await;
    let mut images = Vec::new();
    let mut large = vec![0u8; 8 * 1024 * 1024];
    large[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    for index in 0..4 {
        let file_id = format!("total-download-{index}");
        let path = format!("documents/total-download-{index}.png");
        rig.telegram
            .set_get_file_result(&file_id, json!({ "file_path": path }));
        rig.telegram.set_file_download(&path, large.clone());
        // Metadata has no declared size so the actual decoded total is checked.
        images.push(ImageAttachment {
            file_id,
            mime: ImageMime::Png,
            file_size: None,
            file_name: None,
        });
    }
    dispatch_accepted(&rig, &accepted_album(950, Some("too big total"), &images)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![ALBUM_TOO_LARGE_REPLY.to_owned()]
    );
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.telegram.get_file_requests().len(), 4);
    // The fourth download is capped at the remaining 6 MiB and refused.
    assert_eq!(rig.telegram.file_download_requests().len(), 4);
}

#[tokio::test]
async fn stale_album_oversized_or_invalid_metadata_refuses_without_confirmation_or_pending() {
    let base = unix_now_secs();
    let total_over = (0..4)
        .map(|index| ImageAttachment {
            file_id: format!("stale-total-{index}"),
            mime: ImageMime::Png,
            file_size: Some(8 * 1024 * 1024),
            file_name: Some(format!("secret-total-{index}.png")),
        })
        .collect::<Vec<_>>();
    let item_over = vec![
        ImageAttachment {
            file_id: "stale-item-over".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: Some(MAX_IMAGE_ATTACHMENT_BYTES + 1),
            file_name: None,
        },
        ImageAttachment {
            file_id: "stale-item-small".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: Some(1),
            file_name: None,
        },
    ];
    let too_many = (0..11)
        .map(|index| ImageAttachment {
            file_id: format!("stale-many-{index}"),
            mime: ImageMime::Jpeg,
            file_size: Some(1),
            file_name: None,
        })
        .collect::<Vec<_>>();
    let invalid = vec![
        ImageAttachment {
            file_id: "bad id with space".to_owned(),
            mime: ImageMime::Png,
            file_size: Some(1),
            file_name: None,
        },
        ImageAttachment {
            file_id: "stale-valid-other".to_owned(),
            mime: ImageMime::Png,
            file_size: Some(1),
            file_name: None,
        },
    ];
    let cases: Vec<(&str, Vec<ImageAttachment>, &str)> = vec![
        (
            "reported total over 30 MiB",
            total_over,
            ALBUM_TOO_LARGE_REPLY,
        ),
        ("item over 10 MiB", item_over, ALBUM_TOO_LARGE_REPLY),
        ("more than ten items", too_many, ALBUM_TOO_MANY_IMAGES_REPLY),
        (
            "invalid item metadata",
            invalid,
            ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY,
        ),
    ];
    for (case_index, (label, attachments, expected_reply)) in cases.into_iter().enumerate() {
        let clock = TestClock::new(base);
        let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
        dispatch_accepted(
            &rig,
            &accepted_album_dated(
                1_000 + case_index as i64,
                Some("stale oversized album caption"),
                &attachments,
                base - 1_000,
            ),
        )
        .await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![expected_reply.to_owned()],
            "case {label}"
        );
        assert!(
            rig.telegram.keyboard_messages().is_empty(),
            "case {label}: no stale confirmation keyboard"
        );
        assert!(
            lock_store(&rig.store)
                .list_unconsumed_stale_message_actions()
                .expect("stale actions")
                .is_empty(),
            "case {label}: no pending stale action"
        );
        assert!(
            rig.telegram.get_file_requests().is_empty(),
            "case {label}: no getFile"
        );
        assert!(
            rig.telegram.file_download_requests().is_empty(),
            "case {label}: no download"
        );
        assert!(
            rig.opencode.requests().is_empty(),
            "case {label}: no OpenCode call or session"
        );
        assert!(rig.active_runs().is_empty(), "case {label}: no run created");
    }
}

#[tokio::test]
async fn stale_album_with_unknown_sizes_confirms_then_downloaded_total_cap_refuses() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let mut large = vec![0u8; 8 * 1024 * 1024];
    large[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]);
    let attachments: Vec<ImageAttachment> = (0..4)
        .map(|index| {
            let file_id = format!("stale-unknown-{index}");
            let path = format!("documents/stale-unknown-{index}.png");
            rig.telegram
                .set_get_file_result(&file_id, json!({ "file_path": path }));
            rig.telegram.set_file_download(&path, large.clone());
            ImageAttachment {
                file_id,
                mime: ImageMime::Png,
                file_size: None,
                file_name: None,
            }
        })
        .collect();
    dispatch_accepted(
        &rig,
        &accepted_album_dated(
            1_010,
            Some("unknown sizes stale album"),
            &attachments,
            base - 1_000,
        ),
    )
    .await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    let html = keyboards[0]["text"].as_str().expect("confirmation html");
    assert!(html.contains("Image 1: image/png (size unknown)"), "{html}");
    assert!(html.contains("Image 4: image/png (size unknown)"), "{html}");
    let key = stale_key(&keyboards[0]["reply_markup"]);
    assert_eq!(
        permission_pending(&rig, &key).attachments.len(),
        4,
        "unknown-size metadata still creates one stale pending action"
    );

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale album with unknown sizes");
    rig.drain_outbox().await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == ALBUM_TOO_LARGE_REPLY),
        "{:?}",
        rig.telegram.sent_non_marker_texts()
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 4);
    assert_eq!(rig.telegram.file_download_requests().len(), 4);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn fresh_pdf_with_caption_and_without_caption_sends_one_text_only_prompt() {
    // With a slash-looking caption.
    let capture = LogCapture::start();
    let extracted = "Extracted PDF line one\nExtracted PDF line two";
    let rig = DialogueRig::with_pdf_extractor(Arc::new(FakePdfExtractor::success(extracted))).await;
    let bytes = pdf_bytes();
    let file_id = "SECRET_PDF_FILE_ID";
    let filename = "private-report.pdf";
    let attachment = pdf_attachment_for(file_id, Some(bytes.len() as u64), Some(filename));
    rig.telegram
        .set_image_file(file_id, "documents/secret.pdf.bin", bytes.clone());
    let caption = "/new SECRET_PDF_CAPTION analyze this";
    dispatch_accepted(&rig, &accepted_pdf(200, Some(caption), &attachment)).await;

    let get_file = rig.telegram.get_file_requests();
    assert_eq!(get_file.len(), 1);
    assert_eq!(get_file[0].json(), json!({ "file_id": file_id }));
    let downloads = rig.telegram.file_download_requests();
    assert_eq!(downloads.len(), 1);
    assert_eq!(
        downloads[0].target,
        "/file/bottest-token/documents/secret.pdf.bin"
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_pdf_prompt_request(&prompts[0], &session_id, caption, extracted);
    assert_eq!(rig.active_runs().len(), 1);
    assert!(
        rig.telegram.sent_non_marker_texts().is_empty(),
        "slash caption must not run as a command"
    );
    let logs = capture.contents();
    assert!(
        logs.contains("pdf attachment downloaded and validated"),
        "{logs}"
    );
    assert!(logs.contains("pdf prompt accepted by OpenCode"), "{logs}");
    assert!(logs.contains("truncated=false"), "{logs}");
    assert!(logs.contains(&format!("bytes={}", bytes.len())), "{logs}");
    for secret in [
        file_id,
        filename,
        caption,
        extracted,
        STANDARD.encode(&bytes).as_str(),
        "data:application/pdf",
        TEST_TELEGRAM_TOKEN,
    ] {
        assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
    }

    // Captionless PDF uses the fixed fallback and never adds files.
    let rig = DialogueRig::new().await;
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("captionless-pdf", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("captionless-pdf", "documents/captionless.pdf", bytes);
    dispatch_accepted(&rig, &accepted_pdf(201, None, &attachment)).await;
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_pdf_prompt_request(
        &prompts[0],
        &session_id,
        PDF_PROMPT_FALLBACK_TEXT,
        "Extracted PDF text.",
    );
    assert!(rig.telegram.sent_non_marker_texts().is_empty());
    assert_eq!(rig.active_runs().len(), 1);
}

#[tokio::test]
async fn fresh_truncated_pdf_keeps_marker_and_logs_truncated_flag() {
    let capture = LogCapture::start();
    let truncated_text = "Bounded extracted body\n\n[... PDF text truncated ...]";
    let rig = DialogueRig::with_pdf_extractor(Arc::new(FakePdfExtractor::success_truncated(
        truncated_text,
    )))
    .await;
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("truncated-pdf", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("truncated-pdf", "documents/truncated.pdf", bytes);
    dispatch_accepted(&rig, &accepted_pdf(202, Some("truncated pdf"), &attachment)).await;
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_pdf_prompt_request(&prompts[0], &session_id, "truncated pdf", truncated_text);
    let logs = capture.contents();
    assert!(logs.contains("truncated=true"), "{logs}");
    assert!(logs.contains("chars="), "{logs}");
    assert!(!logs.contains(truncated_text), "{logs}");
}

#[tokio::test]
async fn pdf_oversized_or_invalid_metadata_is_refused_without_download() {
    let bytes = pdf_bytes();
    let oversized = pdf_attachment_for(
        "oversized-pdf",
        Some(MAX_PDF_ATTACHMENT_BYTES + 1),
        Some("secret.pdf"),
    );
    let rig = DialogueRig::new().await;
    rig.telegram
        .set_image_file("oversized-pdf", "documents/secret.pdf", bytes.clone());
    dispatch_accepted(&rig, &accepted_pdf(203, Some("too big"), &oversized)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PDF_TOO_LARGE_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(rig.session(), None);
    assert!(rig.active_runs().is_empty());

    // getFile-reported oversize also refuses before downloading.
    let attachment = pdf_attachment_for("reported-big-pdf", Some(bytes.len() as u64), None);
    let rig = DialogueRig::new().await;
    rig.telegram.set_get_file_result(
        "reported-big-pdf",
        json!({
            "file_path": "documents/reported_big.pdf",
            "file_size": MAX_PDF_ATTACHMENT_BYTES + 1
        }),
    );
    rig.telegram
        .set_file_download("documents/reported_big.pdf", bytes);
    dispatch_accepted(
        &rig,
        &accepted_pdf(204, Some("reported too big"), &attachment),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PDF_TOO_LARGE_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.session(), None);

    // Malformed stored PDF metadata is refused without getFile/download.
    let invalid = pdf_attachment_for("bad id with space", Some(10), None);
    let rig = DialogueRig::new().await;
    dispatch_accepted(&rig, &accepted_pdf(205, Some("invalid metadata"), &invalid)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(rig.session(), None);
}

#[tokio::test]
async fn pdf_download_and_magic_failures_refuse_statically_without_prompt_or_retry() {
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("pdf-bad-download", Some(bytes.len() as u64), None);

    // getFile failure scrubs API errors and never downloads.
    let rig = DialogueRig::new().await;
    rig.telegram
        .fail_next_get_file(500, "internal test-token secret-pdf-file-id failure");
    dispatch_accepted(&rig, &accepted_pdf(210, Some("getFile fails"), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PDF_DOWNLOAD_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(rig.session(), None);

    // HTTP download failure and empty body.
    for (index, case) in ["http", "empty"].into_iter().enumerate() {
        let rig = DialogueRig::new().await;
        let path = format!("documents/download_fail_{index}.pdf");
        rig.telegram
            .set_get_file_result("pdf-bad-download", json!({ "file_path": path }));
        if case == "http" {
            rig.telegram.fail_next_download(404);
        } else {
            rig.telegram.set_file_download(&path, Vec::new());
        }
        dispatch_accepted(
            &rig,
            &accepted_pdf(211 + index as i64, Some("download fails"), &attachment),
        )
        .await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![PDF_DOWNLOAD_FAILED_REPLY.to_owned()],
            "case {case}"
        );
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert!(rig.opencode.prompt_requests().is_empty());
        assert_eq!(rig.session(), None);
    }

    // Non-magic, truncated, and leading-whitespace payloads fail validation.
    for (index, downloaded) in [
        b"GIF89a-not-a-pdf".to_vec(),
        b"%PDF".to_vec(),
        b" %PDF-1.4\n".to_vec(),
    ]
    .into_iter()
    .enumerate()
    {
        let rig = DialogueRig::new().await;
        let path = format!("documents/mismatch_{index}.pdf");
        rig.telegram
            .set_get_file_result("pdf-bad-download", json!({ "file_path": path }));
        rig.telegram.set_file_download(&path, downloaded);
        dispatch_accepted(
            &rig,
            &accepted_pdf(220 + index as i64, Some("bad magic"), &attachment),
        )
        .await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![PDF_INVALID_REPLY.to_owned()],
            "case {index}"
        );
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert!(rig.opencode.prompt_requests().is_empty());
        assert!(rig.active_runs().is_empty());
        assert_eq!(rig.session(), None);
    }
}

#[tokio::test]
async fn pdf_extraction_failures_refuse_statically_without_prompt_run_or_retry() {
    for error in [
        PdfExtractError::Timeout,
        PdfExtractError::MissingBinary,
        PdfExtractError::NonZeroExit,
        PdfExtractError::EmptyOutput,
        PdfExtractError::Io,
        PdfExtractError::InvalidInput,
        PdfExtractError::TempFile,
    ] {
        let rig = DialogueRig::with_pdf_extractor(Arc::new(FakePdfExtractor::failure(error))).await;
        let bytes = pdf_bytes();
        let attachment = pdf_attachment_for("pdf-extract-fail", Some(bytes.len() as u64), None);
        rig.telegram
            .set_image_file("pdf-extract-fail", "documents/extract_fail.pdf", bytes);
        let capture = LogCapture::start();
        dispatch_accepted(
            &rig,
            &accepted_pdf(230, Some("secret caption"), &attachment),
        )
        .await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![PDF_EXTRACTION_FAILED_REPLY.to_owned()],
            "error {error:?}"
        );
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert!(rig.opencode.prompt_requests().is_empty());
        assert!(rig.opencode.session_create_requests().is_empty());
        assert!(rig.active_runs().is_empty());
        assert_eq!(rig.session(), None);
        let logs = capture.contents();
        assert!(logs.contains("pdf text extraction failed"), "{logs}");
        assert!(logs.contains(error.kind()), "{logs}");
        for secret in [
            "pdf-extract-fail",
            "secret caption",
            "base64",
            "data:application/pdf",
            TEST_TELEGRAM_TOKEN,
        ] {
            assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
        }
    }

    // A success-shaped extractor result with only whitespace is still refused.
    let rig = DialogueRig::with_pdf_extractor(Arc::new(FakePdfExtractor::success(" \n\t "))).await;
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("pdf-empty-text", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("pdf-empty-text", "documents/empty_text.pdf", bytes);
    dispatch_accepted(&rig, &accepted_pdf(231, Some("empty text"), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PDF_EXTRACTION_FAILED_REPLY.to_owned()]
    );
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
}

#[tokio::test]
async fn pdf_prompt_failure_marks_run_failed_without_retry_and_redacts_logs() {
    let capture = LogCapture::start();
    let rig = DialogueRig::new().await;
    let bytes = pdf_bytes();
    let extracted = "Extracted PDF text.";
    let attachment = pdf_attachment_for(
        "pdf-prompt-fail",
        Some(bytes.len() as u64),
        Some("secret-prompt-fail.pdf"),
    );
    rig.telegram
        .set_image_file("pdf-prompt-fail", "documents/prompt_fail.pdf", bytes);
    rig.opencode.fail_prompt(500);
    dispatch_accepted(
        &rig,
        &accepted_pdf(232, Some("secret prompt caption"), &attachment),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PROMPT_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);
    // Reconcile never replays the failed prompt.
    rig.dialogue.reconcile().await.expect("reconcile");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let logs = capture.contents();
    assert!(
        logs.contains("OpenCode pdf prompt failed; run will not be retried automatically"),
        "{logs}"
    );
    for secret in [
        "pdf-prompt-fail",
        "secret-prompt-fail.pdf",
        "secret prompt caption",
        extracted,
        STANDARD.encode(pdf_bytes()).as_str(),
        TEST_TELEGRAM_TOKEN,
    ] {
        assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
    }
}

#[tokio::test]
async fn stale_pdf_confirm_shows_caption_metadata_and_sends_once() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let bytes = pdf_bytes();
    let extracted = "Extracted PDF text.";
    let attachment = pdf_attachment_for(
        "stale-pdf-secret-id",
        Some(bytes.len() as u64),
        Some("stale-secret.pdf"),
    );
    rig.telegram
        .set_image_file("stale-pdf-secret-id", "documents/stale.pdf", bytes);
    let caption = "stale <pdf> caption & /new";
    dispatch_accepted(
        &rig,
        &accepted_pdf_dated(240, Some(caption), &attachment, base - 1_000),
    )
    .await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["parse_mode"], json!("HTML"));
    let html = keyboards[0]["text"].as_str().expect("confirmation html");
    assert!(
        html.contains("stale &lt;pdf&gt; caption &amp; /new"),
        "{html}"
    );
    assert!(
        html.contains(&format!(
            "{STALE_PDF_METADATA_PREFIX}{}",
            attachment.metadata_summary()
        )),
        "{html}"
    );
    assert!(html.contains(PDF_MIME), "{html}");
    assert!(!html.contains("stale-pdf-secret-id"), "{html}");
    assert!(!html.contains("stale-secret.pdf"), "{html}");
    assert_balanced_telegram_html(html);
    let key = stale_key(&keyboards[0]["reply_markup"]);
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(pending.prompt_text, caption);
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Pdf(attachment.clone())]
    );
    let debug = format!("{pending:?}");
    for secret in ["stale-pdf-secret-id", "stale-secret.pdf", caption] {
        assert!(!debug.contains(secret), "Debug leaked {secret}: {debug}");
    }

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale pdf");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_pdf_prompt_request(&prompts[0], &session_id, caption, extracted);
    assert_eq!(rig.active_runs().len(), 1);

    // Replayed confirm never downloads or prompts a second time.
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("replayed confirm");
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn stale_captionless_pdf_placeholder_long_document_discard_and_expiry_never_download() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("stale-cap-pdf", Some(bytes.len() as u64), None);

    // Captionless placeholder + metadata without file id.
    dispatch_accepted(
        &rig,
        &accepted_pdf_dated(241, None, &attachment, base - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let html = rig.telegram.keyboard_messages()[0]["text"]
        .as_str()
        .expect("html")
        .to_owned();
    assert!(html.contains(STALE_PDF_PLACEHOLDER), "{html}");
    assert!(
        html.contains(&format!(
            "{STALE_PDF_METADATA_PREFIX}application/pdf ({} bytes)",
            bytes.len()
        )),
        "{html}"
    );
    assert!(!html.contains("stale-cap-pdf"), "{html}");
    let key = stale_key(&keyboard);
    assert_eq!(permission_pending(&rig, &key).prompt_text, "");
    let discard = accepted_callback(CallbackAction::StaleMessageDiscard, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard stale pdf");
    rig.drain_outbox().await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Long captions send a full document before the buttons and never download.
    clock.set(base);
    let long_caption = "L<&>".repeat(1_200);
    dispatch_accepted(
        &rig,
        &accepted_pdf_dated(242, Some(&long_caption), &attachment, base - 1_000),
    )
    .await;
    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert!(
        documents[0]
            .filename
            .starts_with(STALE_MESSAGE_DOCUMENT_PREFIX)
    );
    let expected_document = format!(
        "{long_caption}\n\n{STALE_PDF_METADATA_PREFIX}{}\n",
        attachment.metadata_summary()
    );
    assert_eq!(documents[0].bytes, expected_document.as_bytes());
    assert_eq!(
        documents[0].caption.as_deref(),
        Some(STALE_MESSAGE_DOCUMENT_CAPTION)
    );
    assert!(!documents[0].filename.contains("stale-cap-pdf"));
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(
        keyboards.last().expect("keyboard")["text"],
        json!(STALE_MESSAGE_DOCUMENT_PROMPT)
    );
    let long_key = stale_key(&keyboards.last().expect("keyboard")["reply_markup"]);
    let requests = rig.telegram.requests();
    let document_index = requests
        .iter()
        .rposition(|request| request.path() == "/bottest-token/sendDocument")
        .expect("document request");
    let keyboard_index = requests
        .iter()
        .rposition(|request| {
            request.path() == "/bottest-token/sendMessage"
                && request.json().get("reply_markup").is_some()
        })
        .expect("keyboard request");
    assert!(document_index < keyboard_index);
    let discard = accepted_callback(
        CallbackAction::StaleMessageDiscard,
        &long_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard long stale pdf");
    rig.drain_outbox().await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Expired stale PDF callbacks and reconciliation never download or execute.
    clock.set(base + 500);
    dispatch_accepted(
        &rig,
        &accepted_pdf_dated(243, Some("expiring pdf"), &attachment, base + 500 - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let expired_key = stale_key(&keyboard);
    let message_id = permission_pending(&rig, &expired_key)
        .message_id
        .expect("message id");
    clock.set(base + 800);
    let expired_confirm = accepted_callback(
        CallbackAction::StaleMessageConfirm,
        &expired_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&expired_confirm)
        .await
        .expect("expired confirm");
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    rig.dialogue.reconcile().await.expect("reconcile expiry");
    rig.drain_outbox().await;
    assert_eq!(
        permission_pending(&rig, &expired_key).consumed_at,
        Some(base + 800)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == STALE_MESSAGE_EXPIRED_NOTICE)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
}

#[tokio::test]
async fn stale_pdf_oversized_invalid_and_confirmed_failure_refuse_safely() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let oversized = pdf_attachment_for(
        "stale-pdf-oversized",
        Some(MAX_PDF_ATTACHMENT_BYTES + 1),
        Some("secret.pdf"),
    );
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    dispatch_accepted(
        &rig,
        &accepted_pdf_dated(250, Some("stale too big"), &oversized, base - 1_000),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PDF_TOO_LARGE_REPLY.to_owned()]
    );
    assert!(rig.telegram.keyboard_messages().is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("stale actions")
            .is_empty()
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    let invalid = pdf_attachment_for("bad id", Some(10), None);
    let rig = DialogueRig::with_stale_clock(300, 300, clock.clone()).await;
    dispatch_accepted(
        &rig,
        &accepted_pdf_dated(251, Some("stale invalid"), &invalid, base - 1_000),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY.to_owned()]
    );
    assert!(rig.telegram.keyboard_messages().is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("stale actions")
            .is_empty()
    );
    assert!(rig.telegram.get_file_requests().is_empty());

    // Confirmed stale PDF whose download fails gets a static refusal, no run.
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("stale-fail-pdf", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("stale-fail-pdf", "documents/stale_fail.pdf", bytes);
    dispatch_accepted(
        &rig,
        &accepted_pdf_dated(252, Some("stale fails"), &attachment, base - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    rig.telegram
        .fail_next_get_file(500, "internal test-token failure");
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm failing stale pdf");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == PDF_DOWNLOAD_FAILED_REPLY)
    );
}

#[tokio::test]
async fn busy_pdf_queue_and_interrupt_preserve_metadata_and_dispatch_once() {
    // Queue path.
    let rig = DialogueRig::new().await;
    rig.handle(260, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for(
        "busy-pdf-secret",
        Some(bytes.len() as u64),
        Some("busy-secret.pdf"),
    );
    rig.telegram
        .set_image_file("busy-pdf-secret", "documents/busy.pdf", bytes);
    let caption = "busy pdf caption /new";
    dispatch_accepted(&rig, &accepted_pdf(261, Some(caption), &attachment)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![BUSY_SESSION_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let queue_data = button_data(&keyboard, QUEUE_BUTTON_TEXT);
    let key = queue_data
        .strip_prefix("q:")
        .expect("queue key prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Pdf(attachment.clone())]
    );
    assert_eq!(pending.prompt_text, caption);
    let debug = format!("{pending:?}");
    for secret in ["busy-pdf-secret", "busy-secret.pdf", caption] {
        assert!(!debug.contains(secret), "Debug leaked {secret}: {debug}");
    }

    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue pdf callback");
    rig.drain_outbox().await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].attachments,
        vec![MediaAttachment::Pdf(attachment.clone())]
    );
    assert_eq!(queued[0].prompt_text, caption);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[1].json()["id"],
        json!(queued[0].prompt_message_id.clone())
    );
    assert_pdf_prompt_request(&prompts[1], &session_id, caption, "Extracted PDF text.");
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count(&session_id)
            .expect("count"),
        0
    );

    // Interrupt-and-send path preserves metadata until dispatch.
    let rig = DialogueRig::new().await;
    rig.handle(262, Some("slow first")).await;
    let session_id = rig.session().expect("session");
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("busy-interrupt-pdf", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("busy-interrupt-pdf", "documents/interrupt.pdf", bytes);
    dispatch_accepted(&rig, &accepted_pdf(263, Some("urgent pdf"), &attachment)).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let interrupt_data = button_data(&keyboard, INTERRUPT_BUTTON_TEXT);
    let key = interrupt_data
        .strip_prefix("x:")
        .expect("interrupt key prefix")
        .to_owned();
    let interrupt = accepted_callback(CallbackAction::InterruptAndSend, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&interrupt)
        .await
        .expect("interrupt pdf callback");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_INTERRUPTING_REPLY)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].priority, 1);
    assert_eq!(
        queued[0].attachments,
        vec![MediaAttachment::Pdf(attachment)]
    );
    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_pdf_prompt_request(
        &prompts[1],
        &session_id,
        "urgent pdf",
        "Extracted PDF text.",
    );
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
}

#[tokio::test]
async fn queued_pdf_preparation_failure_fails_run_notifies_and_never_retries() {
    for (case_index, bad_download) in [true, false].into_iter().enumerate() {
        let rig = if bad_download {
            DialogueRig::new().await
        } else {
            DialogueRig::with_pdf_extractor(Arc::new(FakePdfExtractor::failure(
                PdfExtractError::Timeout,
            )))
            .await
        };
        rig.handle(270 + case_index as i64, Some("first")).await;
        let session_id = rig.session().expect("session");
        let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
        let bytes = pdf_bytes();
        let attachment = pdf_attachment_for(
            if bad_download {
                "queued-bad-pdf"
            } else {
                "queued-timeout-pdf"
            },
            Some(bytes.len() as u64),
            None,
        );
        if bad_download {
            rig.telegram.set_image_file(
                "queued-bad-pdf",
                "documents/queued_bad.pdf",
                b"not-a-pdf".to_vec(),
            );
        } else {
            rig.telegram.set_image_file(
                "queued-timeout-pdf",
                "documents/queued_timeout.pdf",
                bytes,
            );
        }
        dispatch_accepted(
            &rig,
            &accepted_pdf(280 + case_index as i64, Some("queued pdf"), &attachment),
        )
        .await;
        let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
        let queue_data = button_data(&keyboard, QUEUE_BUTTON_TEXT);
        let key = queue_data
            .strip_prefix("q:")
            .expect("queue prefix")
            .to_owned();
        let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
        rig.dialogue
            .handle_callback(&queue_callback)
            .await
            .expect("queue pdf");
        assert!(rig.telegram.get_file_requests().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 1);

        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("success event");
        rig.drain_outbox().await;
        assert_eq!(rig.run(1).status, RunStatus::Done);
        assert_eq!(rig.run(2).status, RunStatus::Failed);
        assert!(rig.active_runs().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        let expected = if bad_download {
            PDF_INVALID_REPLY
        } else {
            PDF_EXTRACTION_FAILED_REPLY
        };
        assert!(
            rig.telegram
                .sent_non_marker_texts()
                .iter()
                .any(|text| text == expected),
            "case {case_index}: {:?}",
            rig.telegram.sent_non_marker_texts()
        );
        assert!(
            lock_store(&rig.store)
                .list_queued_prompts(&session_id)
                .expect("queued")
                .is_empty()
        );

        // In-flight was released; the next text message starts a new run and
        // no automatic retry of the failed PDF occurs.
        rig.handle(290 + case_index as i64, Some("after failed queued pdf"))
            .await;
        assert_eq!(rig.opencode.prompt_requests().len(), 2);
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
    }
}

#[tokio::test]
async fn pdf_messages_bypass_form_text_routing_and_slash_captions() {
    let rig = DialogueRig::new().await;
    rig.handle(300, Some("first")).await;
    let session_id = rig.session().expect("session");
    let fields = json!([form_field(
        "q0",
        "Describe",
        Some("Type anything"),
        json!([]),
        true
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_pdf_bypass",
            &session_id,
            "Form waiting",
            fields,
        ))
        .await
        .expect("form created");
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("form-bypass-pdf", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("form-bypass-pdf", "documents/form_bypass.pdf", bytes);
    dispatch_accepted(
        &rig,
        &accepted_pdf(301, Some("/new caption not a form answer"), &attachment),
    )
    .await;
    assert!(rig.opencode.form_reply_requests().is_empty());
    assert!(rig.opencode.form_cancel_requests().is_empty());
    let form = form_pending(&rig, "frm_pdf_bypass");
    assert_eq!(form.status, FormStatus::Active);
    assert_eq!(form.current_field, 0);
    assert!(form.answers.is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(pending.attachments, vec![MediaAttachment::Pdf(attachment)]);
    assert_eq!(pending.prompt_text, "/new caption not a form answer");
}

const VOICE_MODEL_REF: &str = "mockmock/audio-model";
const VOICE_SECRET_FILE_ID: &str = "SECRET_VOICE_FILE_ID";
const VOICE_SECRET_TRANSCRIPT: &str = "SECRET_VOICE_TRANSCRIPT";

fn voice_model_value() -> Value {
    let mut model = mock_model(
        "mockmock",
        "audio-model",
        "mockmock/audio-model",
        Some("Audio Model"),
        Some(true),
    );
    model["type"] = json!("chat");
    model["capabilities"] = json!({ "input": ["text", "image", "audio"] });
    model
}

fn transcription_model_value() -> Value {
    let mut model = mock_model(
        "mockmock",
        "audio-model",
        "mockmock/audio-model",
        Some("Transcription Model"),
        Some(true),
    );
    model["type"] = json!("transcription");
    model["capabilities"] = json!({ "input": ["audio"] });
    model
}

fn voice_bytes() -> Vec<u8> {
    let mut bytes = b"OggS".to_vec();
    bytes.extend_from_slice(&[0u8; 24]);
    bytes.extend_from_slice(b"OpusHead");
    bytes.extend_from_slice(&[1u8; 32]);
    bytes
}

fn voice_attachment_for(
    file_id: &str,
    file_size: Option<u64>,
    duration_secs: u32,
) -> VoiceAttachment {
    VoiceAttachment {
        file_id: file_id.to_owned(),
        file_size,
        duration_secs,
    }
}

fn accepted_voice_dated(
    update_id: i64,
    text: Option<&str>,
    attachment: &VoiceAttachment,
    message_date: i64,
) -> AcceptedUpdate {
    let update = MessageUpdate {
        update_id,
        message_id: None,
        media_group_id: None,
        from_id: Some(OWNER_ID),
        chat_id: CHAT_ID,
        chat_kind: ChatKind::Private,
        text: text.map(str::to_owned),
        message_date,
        attachment: Some(MessageAttachment::Voice(attachment.clone())),
    };
    match admit_update(&update, &[OWNER_ID, OTHER_CHAT_ID as u64]) {
        Admission::Accepted(accepted) => accepted,
        Admission::Rejected(reason) => panic!("voice update must be accepted: {reason}"),
    }
}

fn accepted_voice(
    update_id: i64,
    text: Option<&str>,
    attachment: &VoiceAttachment,
) -> AcceptedUpdate {
    accepted_voice_dated(update_id, text, attachment, unix_now_secs())
}

fn assert_voice_prompt_request(
    request: &crate::test_support::MockRequest,
    session_id: &str,
    transcript: &str,
) {
    assert_eq!(request.target, format!("/api/session/{session_id}/prompt"));
    let body = request.json();
    assert_eq!(
        body["text"],
        json!(format!("{transcript}\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(body["delivery"], json!("queue"));
    assert_eq!(body["resume"], json!(true));
    let id = body["id"].as_str().expect("prompt id");
    assert!(id.starts_with("msg_"), "{id}");
    assert!(
        body.get("files").is_none(),
        "voice prompts must never include files: {body}"
    );
    let text = body["text"].as_str().expect("prompt text");
    assert!(!text.contains("data:audio"), "{text}");
    assert!(!text.contains("base64,"), "{text}");
    assert!(!text.contains("voice.ogg"), "{text}");
}

fn assert_voice_transcription_request(
    request: &crate::test_support::MockRequest,
    expected_audio: &[u8],
) {
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/api/experimental/generate/transcription");
    assert_eq!(
        request.json(),
        json!({
            "model": { "providerID": "mockmock", "id": "audio-model" },
            "audio": {
                "data": STANDARD.encode(expected_audio),
                "mime": "audio/ogg",
                "name": "voice.ogg"
            }
        })
    );
}

#[tokio::test]
async fn voice_disabled_refuses_fresh_stale_and_busy_without_any_backend_work() {
    // Fresh message without configured [voice] transcription_model.
    let rig = DialogueRig::new().await;
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(128), 5);
    rig.telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/disabled.ogg", voice_bytes());
    dispatch_accepted(&rig, &accepted_voice(1, Some("disabled caption"), &voice)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![VOICE_NOT_ENABLED_REPLY.to_owned()]
    );
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
    assert!(rig.telegram.keyboard_messages().is_empty());

    // Busy session still gets the immediate enabled check, with no pending action.
    let rig = DialogueRig::new().await;
    rig.handle(2, Some("first")).await;
    let session_id = rig.session().expect("session");
    assert_eq!(rig.active_runs().len(), 1);
    let requests_before = rig.opencode.requests().len();
    dispatch_accepted(&rig, &accepted_voice(3, Some("busy voice"), &voice)).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == VOICE_NOT_ENABLED_REPLY)
    );
    assert_eq!(rig.opencode.requests().len(), requests_before);
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.telegram.keyboard_messages().is_empty());
    assert_eq!(rig.active_runs().len(), 1);
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("actions")
            .is_empty()
    );
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));

    // Stale message with disabled voice never creates a confirmation.
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let stale_rig = DialogueRig::with_voice_model_and_clock(None, 300, 300, clock).await;
    dispatch_accepted(
        &stale_rig,
        &accepted_voice_dated(4, Some("stale voice"), &voice, base - 1_000),
    )
    .await;
    assert_eq!(
        stale_rig.telegram.sent_non_marker_texts(),
        vec![VOICE_NOT_ENABLED_REPLY.to_owned()]
    );
    assert!(stale_rig.telegram.keyboard_messages().is_empty());
    assert!(stale_rig.opencode.requests().is_empty());
    assert!(stale_rig.telegram.get_file_requests().is_empty());
    assert!(stale_rig.telegram.file_download_requests().is_empty());
    assert!(
        lock_store(&stale_rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("actions")
            .is_empty()
    );
}

#[tokio::test]
async fn fresh_voice_transcribes_once_sends_transcript_as_text_only_prompt_and_redacts_logs() {
    let capture = LogCapture::start();
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    let bytes = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(bytes.len() as u64), 12);
    rig.telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/secret.ogg", bytes.clone());
    let transcript = format!("{VOICE_SECRET_TRANSCRIPT} /new not a command");
    rig.opencode.set_transcription_response(json!({
        "data": {
            "text": format!("  {transcript} \n"),
            "extraField": "ignored"
        },
        "extraEnvelope": true
    }));
    let caption = "voice caption /new";
    dispatch_accepted(&rig, &accepted_voice(10, Some(caption), &voice)).await;

    assert!(
        rig.telegram.sent_non_marker_texts().is_empty(),
        "successful prompt has no immediate reply"
    );
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    let session_id = rig.session().expect("session");
    let catalog = rig.opencode.model_list_requests();
    assert_eq!(catalog.len(), 1);
    let params = query_params(&catalog[0].target);
    assert_eq!(
        params.get("location[directory]").map(String::as_str),
        Some(PROJECT_DIR)
    );
    assert_eq!(params.get("types").map(String::as_str), Some("chat"));
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let transcriptions = rig.opencode.transcription_requests();
    assert_eq!(transcriptions.len(), 1);
    assert_voice_transcription_request(&transcriptions[0], &bytes);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_voice_prompt_request(&prompts[0], &session_id, &transcript);
    let body = prompts[0].json();
    assert!(!body["text"].as_str().unwrap_or_default().contains(caption));
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].prompt_message_id.as_deref(), body["id"].as_str());

    let logs = capture.contents();
    assert!(
        logs.contains("voice attachment downloaded and validated"),
        "{logs}"
    );
    assert!(logs.contains("voice message transcribed"), "{logs}");
    assert!(logs.contains("voice prompt accepted by OpenCode"), "{logs}");
    assert!(logs.contains("audio/ogg"), "{logs}");
    assert!(logs.contains("duration_secs=12"), "{logs}");
    assert!(logs.contains("chars="), "{logs}");
    for secret in [
        VOICE_SECRET_TRANSCRIPT,
        VOICE_SECRET_FILE_ID,
        caption,
        "voice/secret.ogg",
        "data:audio",
        "base64",
        &STANDARD.encode(&bytes),
        TEST_TELEGRAM_TOKEN,
        TEST_OPENCODE_PASSWORD,
    ] {
        assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
    }
}

#[tokio::test]
async fn fresh_voice_accepts_enabled_audio_transcription_type_catalog_model() {
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[transcription_model_value()]);
    let bytes = voice_bytes();
    let voice = voice_attachment_for("voice-transcription-type", Some(bytes.len() as u64), 3);
    rig.telegram
        .set_image_file("voice-transcription-type", "voice/type.ogg", bytes.clone());
    rig.opencode
        .set_transcription_response(json!({ "data": { "text": "typed transcript" } }));
    dispatch_accepted(&rig, &accepted_voice(11, None, &voice)).await;
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_voice_prompt_request(&prompts[0], &session_id, "typed transcript");
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
}

async fn assert_voice_model_unavailable(models: &[Value], fail_catalog: bool) {
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(models);
    if fail_catalog {
        rig.opencode.fail_model_list(500);
    }
    let bytes = voice_bytes();
    let voice = voice_attachment_for("voice-model-unavailable", Some(bytes.len() as u64), 4);
    rig.telegram
        .set_image_file("voice-model-unavailable", "voice/unavailable.ogg", bytes);
    rig.opencode
        .set_transcription_response(json!({ "data": { "text": "must not transcribe" } }));
    dispatch_accepted(&rig, &accepted_voice(20, Some("voice"), &voice)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![VOICE_NOT_AVAILABLE_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert!(rig.opencode.transcription_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
    assert!(rig.telegram.keyboard_messages().is_empty());
}

#[tokio::test]
async fn voice_model_missing_disabled_non_audio_wrong_type_malformed_or_catalog_error_refuses() {
    let disabled = {
        let mut model = voice_model_value();
        model["enabled"] = json!(false);
        model
    };
    let non_audio = {
        let mut model = voice_model_value();
        model["capabilities"] = json!({ "input": ["text", "image"] });
        model
    };
    let wrong_type = {
        let mut model = voice_model_value();
        model["type"] = json!("embedding");
        model
    };
    let malformed_catalog = json!({
        "id": "mockmock/audio-model",
        "modelID": "audio-model"
    });
    assert_voice_model_unavailable(&[], false).await;
    assert_voice_model_unavailable(&[disabled], false).await;
    assert_voice_model_unavailable(&[non_audio], false).await;
    assert_voice_model_unavailable(&[wrong_type], false).await;
    assert_voice_model_unavailable(&[malformed_catalog], false).await;
    assert_voice_model_unavailable(&[voice_model_value()], true).await;
}

#[tokio::test]
async fn voice_metadata_magic_download_and_oversize_failures_refuse_without_prompt_or_run() {
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    let oversized = voice_attachment_for(
        VOICE_SECRET_FILE_ID,
        Some(MAX_VOICE_ATTACHMENT_BYTES + 1),
        5,
    );
    dispatch_accepted(&rig, &accepted_voice(30, Some("too big"), &oversized)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![VOICE_TOO_LARGE_REPLY.to_owned()]
    );
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.telegram.keyboard_messages().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);

    for invalid in [
        voice_attachment_for("bad id with space", Some(10), 5),
        voice_attachment_for("voice-zero", Some(10), 0),
        voice_attachment_for("voice-too-long", Some(10), 301),
        voice_attachment_for("data:audio/ogg;base64,AAAA", Some(10), 5),
    ] {
        let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
        rig.opencode.set_models(&[voice_model_value()]);
        dispatch_accepted(&rig, &accepted_voice(31, Some("invalid"), &invalid)).await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY.to_owned()]
        );
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.telegram.get_file_requests().is_empty());
        assert!(rig.active_runs().is_empty());
    }

    // Oversized getFile metadata refuses before download.
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    let voice = voice_attachment_for("voice-reported-big", Some(100), 6);
    rig.telegram.set_get_file_result(
        "voice-reported-big",
        json!({
            "file_path": "voice/reported_big.ogg",
            "file_size": MAX_VOICE_ATTACHMENT_BYTES + 1
        }),
    );
    rig.telegram
        .set_file_download("voice/reported_big.ogg", voice_bytes());
    dispatch_accepted(&rig, &accepted_voice(32, Some("reported big"), &voice)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![VOICE_TOO_LARGE_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.opencode.session_create_requests().is_empty());

    // Magic mismatches and truncated/Ogg-only/header-too-late payloads.
    let mut opus_too_late = b"OggS".to_vec();
    opus_too_late.resize(57, b'x');
    opus_too_late.extend_from_slice(b"OpusHead");
    let bad_payloads = [
        b"GIF89a-not-audio".to_vec(),
        b"OggS".to_vec(),
        b"NotOggS-012345678901234567890123OpusHead".to_vec(),
        opus_too_late,
        b"OggS012345678901234567890123OpusHea".to_vec(),
    ];
    for (index, bad) in bad_payloads.into_iter().enumerate() {
        let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
        rig.opencode.set_models(&[voice_model_value()]);
        let voice = voice_attachment_for("voice-bad-magic", Some(bad.len() as u64), 7);
        rig.telegram
            .set_image_file("voice-bad-magic", "voice/bad_magic.ogg", bad);
        dispatch_accepted(&rig, &accepted_voice(40 + index as i64, None, &voice)).await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![VOICE_INVALID_REPLY.to_owned()],
            "case {index}"
        );
        assert_eq!(rig.opencode.model_list_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert!(rig.opencode.transcription_requests().is_empty());
        assert!(rig.opencode.prompt_requests().is_empty());
        assert!(rig.opencode.session_create_requests().is_empty());
        assert!(rig.active_runs().is_empty());
    }

    // getFile failure.
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    let voice = voice_attachment_for("voice-getfile-fail", Some(100), 8);
    rig.telegram
        .fail_next_get_file(500, "internal test-token voice-getfile-fail failure");
    dispatch_accepted(&rig, &accepted_voice(50, None, &voice)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![VOICE_DOWNLOAD_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());

    // Download HTTP failure.
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    let voice = voice_attachment_for("voice-download-fail", Some(100), 9);
    rig.telegram.set_image_file(
        "voice-download-fail",
        "voice/download_fail.ogg",
        voice_bytes(),
    );
    rig.telegram.fail_next_download(500);
    dispatch_accepted(&rig, &accepted_voice(51, None, &voice)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![VOICE_DOWNLOAD_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert!(rig.opencode.transcription_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
}

#[tokio::test]
async fn voice_transcription_failures_refuse_without_prompt_run_or_retry() {
    let responses = [
        (
            "api_error",
            json!({ "error": "ignored" }),
            Some((500u16, "transcription failed SECRET_ERROR_ECHO")),
        ),
        ("empty", json!({ "data": { "text": "" } }), None),
        ("whitespace", json!({ "data": { "text": " \n\t " } }), None),
        (
            "overlong",
            json!({ "data": { "text": "a".repeat(20_001) } }),
            None,
        ),
        ("missing_text", json!({ "data": {} }), None),
        ("wrong_type", json!({ "data": { "text": 7 } }), None),
        ("missing_data", json!({ "ok": true }), None),
    ];
    for (index, (label, response, api_error)) in responses.into_iter().enumerate() {
        let capture = LogCapture::start();
        let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
        rig.opencode.set_models(&[voice_model_value()]);
        let bytes = voice_bytes();
        let voice = voice_attachment_for("voice-transcription-fail", Some(bytes.len() as u64), 10);
        rig.telegram
            .set_image_file("voice-transcription-fail", "voice/fail.ogg", bytes);
        rig.opencode.set_transcription_response(response);
        if let Some((status, message)) = api_error {
            rig.opencode
                .fail_transcription_with_message(status, message);
        }
        dispatch_accepted(
            &rig,
            &accepted_voice(60 + index as i64, Some("voice"), &voice),
        )
        .await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![VOICE_TRANSCRIPTION_FAILED_REPLY.to_owned()],
            "case {label}"
        );
        assert_eq!(rig.opencode.model_list_requests().len(), 1, "{label}");
        assert_eq!(rig.telegram.get_file_requests().len(), 1, "{label}");
        assert_eq!(rig.telegram.file_download_requests().len(), 1, "{label}");
        assert_eq!(
            rig.opencode.transcription_requests().len(),
            1,
            "{label}: single attempt"
        );
        assert!(rig.opencode.prompt_requests().is_empty(), "{label}");
        assert!(rig.opencode.session_create_requests().is_empty(), "{label}");
        assert!(rig.active_runs().is_empty(), "{label}");
        assert_eq!(rig.session(), None, "{label}");

        // Reconcile never retries or replays the failed voice message.
        rig.dialogue.reconcile().await.expect("reconcile");
        rig.drain_outbox().await;
        assert_eq!(rig.opencode.transcription_requests().len(), 1, "{label}");
        assert!(rig.opencode.prompt_requests().is_empty(), "{label}");

        let logs = capture.contents();
        assert!(
            logs.contains("voice transcription failed"),
            "{label}: {logs}"
        );
        for secret in [
            "SECRET_ERROR_ECHO",
            VOICE_SECRET_TRANSCRIPT,
            "voice-transcription-fail",
            "voice/fail.ogg",
            "aaaaaaaaaa",
            TEST_TELEGRAM_TOKEN,
            TEST_OPENCODE_PASSWORD,
        ] {
            assert!(
                !logs.contains(secret),
                "{label}: log leaked {secret}: {logs}"
            );
        }
    }
}

#[tokio::test]
async fn voice_prompt_failure_marks_run_failed_without_retry_and_redacts_logs() {
    let capture = LogCapture::start();
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    let bytes = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(bytes.len() as u64), 11);
    rig.telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/prompt_fail.ogg", bytes.clone());
    rig.opencode.set_transcription_response(json!({
        "data": { "text": format!("{VOICE_SECRET_TRANSCRIPT} prompt failure") }
    }));
    rig.opencode.fail_prompt(500);
    dispatch_accepted(&rig, &accepted_voice(70, Some("secret caption"), &voice)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![PROMPT_FAILED_REPLY.to_owned()]
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.run(1).status, RunStatus::Failed);

    rig.dialogue.reconcile().await.expect("reconcile");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);

    let logs = capture.contents();
    assert!(
        logs.contains("OpenCode voice prompt failed; run will not be retried automatically"),
        "{logs}"
    );
    for secret in [
        VOICE_SECRET_TRANSCRIPT,
        VOICE_SECRET_FILE_ID,
        "secret caption",
        "voice/prompt_fail.ogg",
        "data:audio",
        "base64",
        &STANDARD.encode(&bytes),
        TEST_TELEGRAM_TOKEN,
        TEST_OPENCODE_PASSWORD,
    ] {
        assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
    }
}

#[tokio::test]
async fn voice_transcript_slash_is_plain_prompt_and_voice_bypasses_form_routing() {
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    rig.handle(1, Some("/new")).await;
    let session_id = rig.session().expect("session");
    assert_eq!(rig.opencode.session_create_requests().len(), 1);

    let bytes = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(bytes.len() as u64), 12);
    rig.telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/slash.ogg", bytes);
    rig.opencode.set_transcription_response(json!({
        "data": { "text": "/new do not execute this as a command" }
    }));
    dispatch_accepted(&rig, &accepted_voice(2, Some("/start caption"), &voice)).await;
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_voice_prompt_request(
        &prompts[0],
        &session_id,
        "/new do not execute this as a command",
    );
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.opencode.form_reply_requests().len(), 0);

    // Active form while the run is busy: voice goes to busy choice, never form.
    let fields = json!([form_field(
        "q0",
        "Describe",
        Some("Type anything"),
        json!([]),
        true
    )]);
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_voice_bypass",
            &session_id,
            "Form waiting",
            fields,
        ))
        .await
        .expect("form created");
    let second = voice_attachment_for("form-bypass-voice", Some(64), 4);
    dispatch_accepted(
        &rig,
        &accepted_voice(3, Some("/new caption not a form answer"), &second),
    )
    .await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .expect("busy reply"),
        BUSY_SESSION_REPLY
    );
    assert!(rig.opencode.form_reply_requests().is_empty());
    assert!(rig.opencode.form_cancel_requests().is_empty());
    let form = form_pending(&rig, "frm_voice_bypass");
    assert_eq!(form.status, FormStatus::Active);
    assert_eq!(form.current_field, 0);
    assert!(form.answers.is_empty());
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
    assert_eq!(pending.attachments, vec![MediaAttachment::Voice(second)]);
    assert_eq!(pending.prompt_text, "/new caption not a form answer");
}

#[tokio::test]
async fn stale_voice_confirmation_shows_placeholder_metadata_and_sends_once() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_voice_model_and_clock(Some(VOICE_MODEL_REF), 300, 300, clock).await;
    rig.opencode.set_models(&[voice_model_value()]);
    let bytes = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(bytes.len() as u64), 15);
    rig.telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/stale.ogg", bytes.clone());
    rig.opencode.set_transcription_response(json!({
        "data": { "text": "  Stale voice transcript /new  \n" }
    }));
    dispatch_accepted(&rig, &accepted_voice_dated(80, None, &voice, base - 1_000)).await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(keyboards.len(), 1);
    assert_eq!(keyboards[0]["parse_mode"], json!("HTML"));
    let html = keyboards[0]["text"].as_str().expect("confirmation html");
    assert!(html.contains(STALE_VOICE_PLACEHOLDER), "{html}");
    assert!(html.contains(VOICE_MIME), "{html}");
    assert!(
        html.contains(&format!(
            "{STALE_VOICE_METADATA_PREFIX}{}",
            voice.metadata_summary()
        )),
        "{html}"
    );
    assert!(html.contains("15s"), "{html}");
    assert!(html.contains(&format!("{} bytes", bytes.len())), "{html}");
    assert!(!html.contains(VOICE_SECRET_FILE_ID), "{html}");
    assert_balanced_telegram_html(html);
    let key = stale_key(&keyboards[0]["reply_markup"]);
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
    assert_eq!(pending.prompt_text, "");
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Voice(voice.clone())]
    );
    let debug = format!("{pending:?}");
    assert!(!debug.contains(VOICE_SECRET_FILE_ID), "{debug}");

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale voice");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    let session_id = rig.session().expect("session");
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_voice_prompt_request(&prompts[0], &session_id, "Stale voice transcript /new");
    assert_eq!(rig.active_runs().len(), 1);

    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("replayed confirm");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
}

#[tokio::test]
async fn stale_voice_discard_long_document_expiry_and_metadata_refusals_never_download() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig =
        DialogueRig::with_voice_model_and_clock(Some(VOICE_MODEL_REF), 300, 300, clock.clone())
            .await;
    rig.opencode.set_models(&[voice_model_value()]);
    let bytes = voice_bytes();
    let voice = voice_attachment_for("stale-discard-voice", Some(bytes.len() as u64), 8);
    rig.telegram
        .set_image_file("stale-discard-voice", "voice/stale_discard.ogg", bytes);

    // Captionless placeholder + Discard.
    dispatch_accepted(&rig, &accepted_voice_dated(90, None, &voice, base - 1_000)).await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let key = stale_key(&keyboard);
    assert_eq!(permission_pending(&rig, &key).prompt_text, "");
    let discard = accepted_callback(CallbackAction::StaleMessageDiscard, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard stale voice");
    rig.drain_outbox().await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Long caption sends the full document before buttons; Discard never downloads.
    clock.set(base);
    let long_caption = "V<&>".repeat(1_200);
    dispatch_accepted(
        &rig,
        &accepted_voice_dated(91, Some(&long_caption), &voice, base - 1_000),
    )
    .await;
    let documents = rig.telegram.sent_documents();
    assert_eq!(documents.len(), 1);
    assert!(
        documents[0]
            .filename
            .starts_with(STALE_MESSAGE_DOCUMENT_PREFIX)
    );
    let expected_document = format!(
        "{long_caption}\n\n{STALE_VOICE_METADATA_PREFIX}{}\n",
        voice.metadata_summary()
    );
    assert_eq!(documents[0].bytes, expected_document.as_bytes());
    assert_eq!(
        documents[0].caption.as_deref(),
        Some(STALE_MESSAGE_DOCUMENT_CAPTION)
    );
    assert!(!documents[0].filename.contains("stale-discard-voice"));
    let keyboards = rig.telegram.keyboard_messages();
    assert_eq!(
        keyboards.last().expect("keyboard")["text"],
        json!(STALE_MESSAGE_DOCUMENT_PROMPT)
    );
    let long_key = stale_key(&keyboards.last().expect("keyboard")["reply_markup"]);
    let requests = rig.telegram.requests();
    let document_index = requests
        .iter()
        .rposition(|request| request.path() == "/bottest-token/sendDocument")
        .expect("document request");
    let keyboard_index = requests
        .iter()
        .rposition(|request| {
            request.path() == "/bottest-token/sendMessage"
                && request.json().get("reply_markup").is_some()
        })
        .expect("keyboard request");
    assert!(document_index < keyboard_index);
    let discard = accepted_callback(
        CallbackAction::StaleMessageDiscard,
        &long_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard long stale voice");
    rig.drain_outbox().await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Expiry: callbacks and reconciliation never download/transcribe.
    clock.set(base + 500);
    dispatch_accepted(
        &rig,
        &accepted_voice_dated(92, Some("expiring voice"), &voice, base + 500 - 1_000),
    )
    .await;
    let keyboard = rig.telegram.last_reply_markup().expect("keyboard");
    let expired_key = stale_key(&keyboard);
    let message_id = permission_pending(&rig, &expired_key)
        .message_id
        .expect("message id");
    clock.set(base + 800);
    let expired_confirm = accepted_callback(
        CallbackAction::StaleMessageConfirm,
        &expired_key,
        OWNER_ID,
        CHAT_ID,
    );
    rig.dialogue
        .handle_callback(&expired_confirm)
        .await
        .expect("expired confirm");
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_UNAVAILABLE_REPLY)
    );
    rig.dialogue.reconcile().await.expect("reconcile expiry");
    rig.drain_outbox().await;
    assert_eq!(
        permission_pending(&rig, &expired_key).consumed_at,
        Some(base + 800)
    );
    assert_edit_removed_keyboard(&rig, CHAT_ID, message_id).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == STALE_MESSAGE_EXPIRED_NOTICE)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());

    // Oversized and invalid stale voice metadata refuse before confirmation.
    let oversized = voice_attachment_for(
        "stale-oversized-voice",
        Some(MAX_VOICE_ATTACHMENT_BYTES + 1),
        5,
    );
    let rig = DialogueRig::with_voice_model_and_clock(
        Some(VOICE_MODEL_REF),
        300,
        300,
        TestClock::new(base),
    )
    .await;
    rig.opencode.set_models(&[voice_model_value()]);
    dispatch_accepted(
        &rig,
        &accepted_voice_dated(93, Some("stale too big"), &oversized, base - 1_000),
    )
    .await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![VOICE_TOO_LARGE_REPLY.to_owned()]
    );
    assert!(rig.telegram.keyboard_messages().is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("actions")
            .is_empty()
    );
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());

    let invalid = voice_attachment_for("bad id", Some(10), 301);
    dispatch_accepted(
        &rig,
        &accepted_voice_dated(94, Some("stale invalid"), &invalid, base - 1_000),
    )
    .await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some(ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY)
    );
    assert!(rig.telegram.keyboard_messages().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
}

#[tokio::test]
async fn stale_voice_confirmed_model_download_and_transcription_failures_refuse_without_retry() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let bytes = voice_bytes();
    let voice = voice_attachment_for("stale-fail-voice", Some(bytes.len() as u64), 6);

    // Model unavailable at confirm time: no download/transcription/prompt.
    let rig =
        DialogueRig::with_voice_model_and_clock(Some(VOICE_MODEL_REF), 300, 300, clock.clone())
            .await;
    rig.opencode.set_models(&[]);
    rig.telegram
        .set_image_file("stale-fail-voice", "voice/stale_fail.ogg", bytes.clone());
    dispatch_accepted(
        &rig,
        &accepted_voice_dated(100, Some("stale unavailable"), &voice, base - 1_000),
    )
    .await;
    let key = stale_key(&rig.telegram.last_reply_markup().expect("keyboard"));
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm unavailable stale voice");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == VOICE_NOT_AVAILABLE_REPLY)
    );

    // Invalid downloaded magic: static refusal, no transcription/prompt/run.
    let rig =
        DialogueRig::with_voice_model_and_clock(Some(VOICE_MODEL_REF), 300, 300, clock.clone())
            .await;
    rig.opencode.set_models(&[voice_model_value()]);
    rig.telegram.set_image_file(
        "stale-fail-voice",
        "voice/stale_bad.ogg",
        b"not-ogg".to_vec(),
    );
    dispatch_accepted(
        &rig,
        &accepted_voice_dated(101, Some("stale bad"), &voice, base - 1_000),
    )
    .await;
    let key = stale_key(&rig.telegram.last_reply_markup().expect("keyboard"));
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm bad stale voice");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert!(rig.opencode.transcription_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == VOICE_INVALID_REPLY)
    );

    // Transcription API failure: static refusal, no prompt/run/retry.
    let rig = DialogueRig::with_voice_model_and_clock(Some(VOICE_MODEL_REF), 300, 300, clock).await;
    rig.opencode.set_models(&[voice_model_value()]);
    rig.telegram
        .set_image_file("stale-fail-voice", "voice/stale_transcribe.ogg", bytes);
    rig.opencode.fail_transcription(500);
    dispatch_accepted(
        &rig,
        &accepted_voice_dated(102, Some("stale transcription fails"), &voice, base - 1_000),
    )
    .await;
    let key = stale_key(&rig.telegram.last_reply_markup().expect("keyboard"));
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm failing stale voice");
    rig.drain_outbox().await;
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == VOICE_TRANSCRIPTION_FAILED_REPLY)
    );
    rig.dialogue.reconcile().await.expect("reconcile");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
}

#[tokio::test]
async fn busy_voice_queue_stores_metadata_only_and_dispatches_transcription_once() {
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    rig.handle(110, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let bytes = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(bytes.len() as u64), 14);
    rig.telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/busy.ogg", bytes.clone());
    let transcript = format!("{VOICE_SECRET_TRANSCRIPT} queued");
    rig.opencode.set_transcription_response(json!({
        "data": { "text": transcript.clone() }
    }));
    let caption = "busy voice caption /new";
    dispatch_accepted(&rig, &accepted_voice(111, Some(caption), &voice)).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec![BUSY_SESSION_REPLY.to_owned()]
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue key prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(
        pending.attachments,
        vec![MediaAttachment::Voice(voice.clone())]
    );
    assert_eq!(pending.prompt_text, caption);
    let pending_debug = format!("{pending:?}");
    for secret in [VOICE_SECRET_FILE_ID, caption, VOICE_SECRET_TRANSCRIPT] {
        assert!(
            !pending_debug.contains(secret),
            "Debug leaked {secret}: {pending_debug}"
        );
    }

    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue voice callback");
    rig.drain_outbox().await;
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(
        queued[0].attachments,
        vec![MediaAttachment::Voice(voice.clone())]
    );
    assert_eq!(queued[0].prompt_text, caption);
    let queued_debug = format!("{queued:?}");
    for secret in [VOICE_SECRET_FILE_ID, caption, VOICE_SECRET_TRANSCRIPT] {
        assert!(
            !queued_debug.contains(secret),
            "Debug leaked {secret}: {queued_debug}"
        );
    }

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[1].json()["id"],
        json!(queued[0].prompt_message_id.clone())
    );
    assert_voice_prompt_request(&prompts[1], &session_id, &transcript);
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
async fn busy_voice_interrupt_queues_metadata_only_until_dispatch() {
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    rig.handle(120, Some("slow first")).await;
    let session_id = rig.session().expect("session");
    let bytes = voice_bytes();
    let voice = voice_attachment_for("busy-interrupt-voice", Some(bytes.len() as u64), 9);
    rig.telegram
        .set_image_file("busy-interrupt-voice", "voice/interrupt.ogg", bytes);
    rig.opencode
        .set_transcription_response(json!({ "data": { "text": "urgent transcript" } }));
    dispatch_accepted(&rig, &accepted_voice(121, Some("urgent voice"), &voice)).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, INTERRUPT_BUTTON_TEXT)
        .strip_prefix("x:")
        .expect("interrupt key prefix")
        .to_owned();
    let interrupt = accepted_callback(CallbackAction::InterruptAndSend, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&interrupt)
        .await
        .expect("interrupt voice callback");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_INTERRUPTING_REPLY)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].priority, 1);
    assert_eq!(queued[0].attachments, vec![MediaAttachment::Voice(voice)]);
    assert_eq!(queued[0].prompt_text, "urgent voice");
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            &session_id,
        ))
        .await
        .expect("interrupted event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert_eq!(rig.telegram.get_file_requests().len(), 1);
    assert_eq!(rig.telegram.file_download_requests().len(), 1);
    assert_eq!(rig.opencode.transcription_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_voice_prompt_request(&prompts[1], &session_id, "urgent transcript");
    let active = rig.active_runs();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].id, 2);
}

#[tokio::test]
async fn queued_voice_preparation_and_transcription_failures_fail_run_without_retry_or_requeue() {
    for (case_index, magic_failure) in [true, false].into_iter().enumerate() {
        let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
        rig.opencode.set_models(&[voice_model_value()]);
        rig.handle(130 + case_index as i64, Some("first")).await;
        let session_id = rig.session().expect("session");
        let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
        let voice = voice_attachment_for(
            if magic_failure {
                "queued-bad-voice"
            } else {
                "queued-transcribe-voice"
            },
            Some(128),
            10,
        );
        let payload = if magic_failure {
            b"not-ogg-audio".to_vec()
        } else {
            voice_bytes()
        };
        rig.telegram
            .set_image_file(voice.file_id.as_str(), "voice/queued_fail.ogg", payload);
        if !magic_failure {
            rig.opencode.fail_transcription(500);
        }
        dispatch_accepted(
            &rig,
            &accepted_voice(140 + case_index as i64, Some("queued voice"), &voice),
        )
        .await;
        let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
        let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
            .strip_prefix("q:")
            .expect("queue prefix")
            .to_owned();
        let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
        rig.dialogue
            .handle_callback(&queue_callback)
            .await
            .expect("queue voice");
        assert!(rig.telegram.get_file_requests().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 1);

        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("success event");
        rig.drain_outbox().await;
        assert_eq!(rig.run(1).status, RunStatus::Done, "case {case_index}");
        assert_eq!(rig.run(2).status, RunStatus::Failed, "case {case_index}");
        assert!(rig.active_runs().is_empty(), "case {case_index}");
        assert_eq!(rig.opencode.prompt_requests().len(), 1, "case {case_index}");
        assert_eq!(rig.opencode.model_list_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert_eq!(
            rig.opencode.transcription_requests().len(),
            usize::from(!magic_failure),
            "case {case_index}"
        );
        let expected = if magic_failure {
            VOICE_INVALID_REPLY
        } else {
            VOICE_TRANSCRIPTION_FAILED_REPLY
        };
        assert!(
            rig.telegram
                .sent_non_marker_texts()
                .iter()
                .any(|text| text == expected),
            "case {case_index}: {:?}",
            rig.telegram.sent_non_marker_texts()
        );
        assert!(
            lock_store(&rig.store)
                .list_queued_prompts(&session_id)
                .expect("queued")
                .is_empty()
        );

        // Reconcile and new input never replay/requeue; in-flight is released.
        rig.dialogue.reconcile().await.expect("reconcile");
        rig.drain_outbox().await;
        assert_eq!(rig.opencode.prompt_requests().len(), 1, "case {case_index}");
        rig.handle(160 + case_index as i64, Some("after failed queued voice"))
            .await;
        assert_eq!(rig.opencode.prompt_requests().len(), 2, "case {case_index}");
        assert_eq!(rig.active_runs().len(), 1, "case {case_index}");
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(
            rig.opencode.transcription_requests().len(),
            usize::from(!magic_failure),
            "case {case_index}"
        );
    }
}

#[tokio::test]
async fn voice_busy_queue_and_dispatch_never_leak_transcript_audio_file_id_or_token_to_logs_or_store()
 {
    let capture = LogCapture::start();
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[voice_model_value()]);
    rig.handle(170, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let bytes = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(bytes.len() as u64), 13);
    rig.telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/leak_check.ogg", bytes.clone());
    let transcript = format!("{VOICE_SECRET_TRANSCRIPT} leak check");
    rig.opencode.set_transcription_response(json!({
        "data": { "text": transcript.clone() }
    }));
    dispatch_accepted(&rig, &accepted_voice(171, None, &voice)).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue voice");
    rig.drain_outbox().await;

    // The persisted pending/queued metadata has never seen the transcript or audio.
    for pending in lock_store(&rig.store)
        .list_unconsumed_permission_actions()
        .expect("pending")
    {
        assert!(!format!("{pending:?}").contains(VOICE_SECRET_TRANSCRIPT));
    }
    let queued = lock_store(&rig.store)
        .list_queued_prompts(&session_id)
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt_text, "");
    assert_eq!(queued[0].attachments, vec![MediaAttachment::Voice(voice)]);

    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.prompt_requests().len(), 2);
    assert_eq!(rig.active_runs().len(), 1);

    let logs = capture.contents();
    assert!(
        logs.contains("queued voice prompt accepted by OpenCode"),
        "{logs}"
    );
    let forbidden = [
        VOICE_SECRET_TRANSCRIPT.to_owned(),
        VOICE_SECRET_FILE_ID.to_owned(),
        "voice/leak_check.ogg".to_owned(),
        "data:audio".to_owned(),
        "base64".to_owned(),
        STANDARD.encode(&bytes),
        TEST_TELEGRAM_TOKEN.to_owned(),
        TEST_OPENCODE_PASSWORD.to_owned(),
    ];
    for secret in &forbidden {
        assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
    }
    assert!(
        lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queued")
            .is_empty()
    );
}

#[tokio::test]
async fn queued_voice_disabled_or_unavailable_model_fails_with_static_notice_without_download() {
    // Disabled voice: a queued voice row (for example from before a config change/restart)
    // fails the queued run with the not-enabled refusal and no backend work.
    let rig = DialogueRig::new().await;
    rig.handle(900, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let voice = voice_attachment_for("queued-disabled-voice", Some(64), 5);
    lock_store(&rig.store)
        .enqueue_prompt(&NewQueuedPrompt {
            chat_id: CHAT_ID,
            session_id: session_id.clone(),
            prompt_text: String::new(),
            prompt_message_id: "msg_queued_disabled_voice".to_owned(),
            priority: 0,
            created_at: unix_now_secs(),
            attachments: vec![MediaAttachment::Voice(voice.clone())],
        })
        .expect("enqueue disabled voice");
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.run(2).status, RunStatus::Failed);
    assert!(rig.active_runs().is_empty());
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.model_list_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == VOICE_NOT_ENABLED_REPLY)
    );
    assert!(
        lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queued")
            .is_empty()
    );

    // Enabled config but the model became unavailable/non-audio before queued dispatch.
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.opencode.set_models(&[]);
    rig.handle(910, Some("first")).await;
    let session_id = rig.session().expect("session");
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    let voice = voice_attachment_for("queued-unavailable-voice", Some(64), 5);
    dispatch_accepted(&rig, &accepted_voice(911, Some("queued voice"), &voice)).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let queue_callback = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue_callback)
        .await
        .expect("queue voice");
    rig.drain_outbox().await;
    assert!(rig.opencode.model_list_requests().is_empty());
    rig.opencode
        .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(rig.run(2).status, RunStatus::Failed);
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.opencode.model_list_requests().len(), 1);
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.transcription_requests().is_empty());
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == VOICE_NOT_AVAILABLE_REPLY)
    );
    assert!(
        lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queued")
            .is_empty()
    );
}

#[tokio::test]
async fn mode_command_switches_modes_updates_status_help_and_allows_active_run() {
    let rig = DialogueRig::new().await;
    assert_eq!(
        lock_store(&rig.store)
            .get_mode(CHAT_ID)
            .expect("default mode"),
        ChatMode::Pult
    );

    rig.handle(1, Some("/mode")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts(),
        vec!["Mode: pult.".to_owned()]
    );

    rig.handle(2, Some("/mode bridge")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[1], "Mode: bridge.");
    assert_eq!(
        lock_store(&rig.store)
            .get_mode(CHAT_ID)
            .expect("bridge mode"),
        ChatMode::Bridge
    );
    assert_eq!(rig.session(), None);
    assert!(
        rig.opencode.requests().is_empty(),
        "/mode must not call OpenCode or create/switch sessions"
    );

    rig.handle(3, Some("/status")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[2],
        status_text_for_mode(
            "bridge",
            "disabled",
            "OpenCode: connected (version 2.7.0)",
            PROJECT_NAME,
            "none",
            "none",
            "none",
            0,
            0
        )
    );

    rig.handle(4, Some("/help")).await;
    let help = rig.telegram.sent_non_marker_texts()[3].clone();
    assert_eq!(help, help_text("bridge", PROJECT_NAME, "none", "disabled"));
    assert!(help.contains("/mode [pult|bridge]"), "{help}");
    assert!(help.contains("durable outbox"), "{help}");
    assert!(help.contains("/resume"), "{help}");
    assert!(help.contains("/new"), "{help}");
    assert!(!help.contains(PROJECT_DIR), "{help}");

    // Commands still work in bridge mode: /new explicitly binds a session.
    rig.handle(5, Some("/new")).await;
    let session_id = rig.session().expect("session created in bridge mode");
    assert_eq!(rig.telegram.sent_non_marker_texts()[4], NEW_SESSION_REPLY);
    assert_eq!(rig.opencode.session_create_requests().len(), 1);

    rig.handle(6, Some("/status")).await;
    let status = rig.telegram.sent_non_marker_texts()[5].clone();
    assert!(status.contains("Mode: bridge\n"), "{status}");
    assert!(
        status.contains(&format!("Session: {session_id}\n")),
        "{status}"
    );
    assert!(status.ends_with("Mirror: active"), "{status}");
    assert!(!status.contains(PROJECT_DIR), "{status}");

    rig.handle(7, Some("/help")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[6],
        help_text("bridge", PROJECT_NAME, &session_id, "active")
    );

    // Mode switching is allowed during an active run and keeps binding/history.
    rig.handle(8, Some("active bridge input")).await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("active bridge input\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    let active_runs = rig.active_runs();
    assert_eq!(active_runs.len(), 1);
    assert_eq!(active_runs[0].session_id, session_id);
    let prompt_count = rig.opencode.prompt_requests().len();
    let create_count = rig.opencode.session_create_requests().len();

    rig.handle(9, Some("/mode pult")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[7], "Mode: pult.");
    assert_eq!(
        lock_store(&rig.store).get_mode(CHAT_ID).expect("pult mode"),
        ChatMode::Pult
    );
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
    assert_eq!(rig.active_runs().len(), 1);
    assert_eq!(rig.run(1).status, RunStatus::Running);
    assert_eq!(rig.opencode.prompt_requests().len(), prompt_count);
    assert_eq!(rig.opencode.session_create_requests().len(), create_count);

    rig.handle(10, Some("/status")).await;
    let status = rig.telegram.sent_non_marker_texts()[8].clone();
    assert!(status.contains("Mode: pult\n"), "{status}");
    assert!(
        status.contains(&format!("Session: {session_id}\n")),
        "{status}"
    );
    assert!(status.contains("Active run: running\n"), "{status}");
    assert!(status.ends_with("Mirror: active"), "{status}");

    // Existing active run final answer is unchanged by the mode switch.
    rig.complete_with_answer(&session_id, FINAL_ANSWER).await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert_eq!(
        rig.telegram.sent_non_marker_texts().last(),
        Some(&FINAL_ANSWER.to_owned())
    );
    assert!(!FINAL_ANSWER.contains(TELEGRAM_ORIGIN_MARKER));

    // Invalid/usage forms are static and never modify state or call backend.
    let prompt_count = rig.opencode.prompt_requests().len();
    for (index, (text, expected)) in [
        ("/mode PULT", MODE_INVALID_ARGUMENT_REPLY),
        ("/mode Bridge", MODE_INVALID_ARGUMENT_REPLY),
        ("/mode /bridge", MODE_INVALID_ARGUMENT_REPLY),
        ("/mode telegram", MODE_INVALID_ARGUMENT_REPLY),
        ("/mode pult extra", MODE_USAGE_REPLY),
        ("/mode bridge pult", MODE_USAGE_REPLY),
        ("/mode@bad-name bridge", UNKNOWN_COMMAND_REPLY),
        ("/mode/", UNKNOWN_COMMAND_REPLY),
    ]
    .into_iter()
    .enumerate()
    {
        rig.handle(20 + index as i64, Some(text)).await;
        let reply = rig
            .telegram
            .sent_non_marker_texts()
            .last()
            .cloned()
            .expect("reply");
        assert_eq!(reply, expected, "unexpected reply for {text:?}");
        for raw in ["PULT", "Bridge", "/bridge", "telegram", "extra"] {
            assert!(!reply.contains(raw), "raw mode argument leaked: {reply}");
        }
    }
    assert_eq!(rig.opencode.prompt_requests().len(), prompt_count);
    assert_eq!(
        lock_store(&rig.store)
            .get_mode(CHAT_ID)
            .expect("mode unchanged"),
        ChatMode::Pult
    );
    assert_eq!(rig.session().as_deref(), Some(session_id.as_str()));
}

#[tokio::test]
async fn live_mirror_pause_state_resumes_only_after_successful_resume_new_or_mode() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("/mode bridge")).await;
    rig.handle(2, Some("/new")).await;
    let session_id = rig.session().expect("new session");
    assert_eq!(
        rig.mirror_control
            .state_for(CHAT_ID, ChatMode::Bridge, Some(&session_id))
            .status_line(),
        "Mirror: active"
    );

    assert!(rig.mirror_control.mark_paused(CHAT_ID, &session_id));
    rig.handle(3, Some("/status")).await;
    let status = rig
        .telegram
        .sent_non_marker_texts()
        .last()
        .cloned()
        .expect("status");
    assert!(
        status.ends_with("Mirror: paused: session unavailable"),
        "{status}"
    );
    assert!(!status.contains(PROJECT_DIR), "{status}");
    rig.handle(4, Some("/help")).await;
    let help = rig
        .telegram
        .sent_non_marker_texts()
        .last()
        .cloned()
        .expect("help");
    assert!(
        help.ends_with("Mirror: paused: session unavailable"),
        "{help}"
    );
    assert!(!help.contains(PROJECT_DIR), "{help}");

    // Failed commands do not clear the pause.
    rig.handle(5, Some("/resume ses_missing")).await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some(RESUME_SESSION_NOT_FOUND_REPLY)
    );
    assert!(rig.mirror_control.is_paused(CHAT_ID, &session_id));
    rig.opencode.fail_session_create(500);
    rig.handle(6, Some("/new")).await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some(NEW_SESSION_FAILED_REPLY)
    );
    assert!(rig.mirror_control.is_paused(CHAT_ID, &session_id));
    rig.handle(7, Some("/mode BAD")).await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some(MODE_INVALID_ARGUMENT_REPLY)
    );
    assert!(rig.mirror_control.is_paused(CHAT_ID, &session_id));
    rig.handle(8, Some("/mode")).await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some("Mode: bridge.")
    );
    assert!(rig.mirror_control.is_paused(CHAT_ID, &session_id));

    // Successful /resume clears the pause and reports active.
    rig.handle(9, Some(&format!("/resume {session_id}"))).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .is_some_and(|reply| reply.starts_with(RESUMED_SESSION_PREFIX)),
        "{:?}",
        rig.telegram.sent_non_marker_texts().last()
    );
    assert!(!rig.mirror_control.is_paused(CHAT_ID, &session_id));
    rig.handle(10, Some("/status")).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .is_some_and(|status| status.ends_with("Mirror: active")),
        "{:?}",
        rig.telegram.sent_non_marker_texts().last()
    );

    // Successful /new clears the pause for the newly bound session.
    assert!(rig.mirror_control.mark_paused(CHAT_ID, &session_id));
    rig.opencode.allow_session_create();
    rig.handle(11, Some("/new")).await;
    let new_session = rig.session().expect("new session");
    assert_ne!(new_session, session_id);
    assert!(!rig.mirror_control.is_paused(CHAT_ID, &new_session));
    assert_eq!(
        rig.mirror_control
            .state_for(CHAT_ID, ChatMode::Bridge, Some(&new_session))
            .status_line(),
        "Mirror: active"
    );

    // Successful /mode bridge clears a pause even for the same session.
    assert!(rig.mirror_control.mark_paused(CHAT_ID, &new_session));
    rig.handle(12, Some("/mode bridge")).await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some("Mode: bridge.")
    );
    assert!(!rig.mirror_control.is_paused(CHAT_ID, &new_session));
    rig.handle(13, Some("/status")).await;
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .is_some_and(|status| status.ends_with("Mirror: active"))
    );

    // /mode pult disables mirror status regardless of a pause; /mode bridge rechecks.
    assert!(rig.mirror_control.mark_paused(CHAT_ID, &new_session));
    rig.handle(14, Some("/mode pult")).await;
    rig.handle(15, Some("/status")).await;
    let status = rig
        .telegram
        .sent_non_marker_texts()
        .last()
        .cloned()
        .expect("status");
    assert!(status.contains("Mode: pult\n"), "{status}");
    assert!(status.ends_with("Mirror: active"), "{status}");
    rig.handle(16, Some("/mode bridge")).await;
    rig.handle(17, Some("/status")).await;
    let status = rig
        .telegram
        .sent_non_marker_texts()
        .last()
        .cloned()
        .expect("status");
    assert!(status.ends_with("Mirror: active"), "{status}");
}

#[tokio::test]
async fn bridge_without_session_refuses_text_and_media_without_side_effects() {
    let rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    rig.set_mode(ChatMode::Bridge);

    rig.handle(1, Some("bridge text without binding")).await;

    let png = png_bytes();
    let image = image_attachment_for("bridge-no-session-image", ImageMime::Png, &png, None);
    rig.telegram.set_image_file(
        "bridge-no-session-image",
        "photos/no-session.png",
        png.clone(),
    );
    dispatch_accepted(&rig, &accepted_image(2, Some("caption"), &image)).await;

    let jpeg = jpeg_bytes();
    let album_first = image_attachment_for("bridge-no-session-a1", ImageMime::Png, &png, None);
    let album_second = image_attachment_for("bridge-no-session-a2", ImageMime::Jpeg, &jpeg, None);
    rig.telegram.set_image_file(
        "bridge-no-session-a1",
        "photos/no-session-a1.png",
        png.clone(),
    );
    rig.telegram.set_image_file(
        "bridge-no-session-a2",
        "photos/no-session-a2.jpg",
        jpeg.clone(),
    );
    dispatch_accepted(
        &rig,
        &accepted_album(3, Some("album caption"), &[album_first, album_second]),
    )
    .await;

    let pdf_bytes = pdf_bytes();
    let pdf = pdf_attachment_for(
        "bridge-no-session-pdf",
        Some(pdf_bytes.len() as u64),
        Some("no-session.pdf"),
    );
    rig.telegram.set_image_file(
        "bridge-no-session-pdf",
        "documents/no-session.pdf",
        pdf_bytes,
    );
    dispatch_accepted(&rig, &accepted_pdf(4, Some("pdf caption"), &pdf)).await;

    let audio = voice_bytes();
    let voice = voice_attachment_for("bridge-no-session-voice", Some(audio.len() as u64), 7);
    rig.telegram
        .set_image_file("bridge-no-session-voice", "voice/no-session.ogg", audio);
    dispatch_accepted(&rig, &accepted_voice(5, Some("voice caption"), &voice)).await;

    dispatch_accepted(
        &rig,
        &accepted_unsupported_dated(6, Some("/new ignored caption"), unix_now_secs()),
    )
    .await;

    let replies = rig.telegram.sent_non_marker_texts();
    assert_eq!(replies.len(), 6, "{replies:?}");
    assert!(
        replies.iter().all(|reply| reply == BRIDGE_NO_SESSION_REPLY),
        "{replies:?}"
    );
    assert!(
        replies
            .iter()
            .all(|reply| !reply.contains("bridge text without binding")),
        "{replies:?}"
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.telegram.keyboard_messages().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.session(), None);
    assert!(rig.active_runs().is_empty());
    assert!(lock_store(&rig.store).list_all().expect("inbox").is_empty());
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_stale_message_actions()
            .expect("stale actions")
            .is_empty()
    );

    // Switching back to pult restores auto-create; the marker is appended in both modes.
    rig.set_mode(ChatMode::Pult);
    rig.handle(7, Some("pult auto create")).await;
    assert!(rig.session().is_some());
    assert_eq!(rig.opencode.session_create_requests().len(), 1);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("pult auto create\n{TELEGRAM_ORIGIN_MARKER}"))
    );
}

#[tokio::test]
async fn bridge_without_session_stale_confirm_then_shows_guidance_without_download_or_run() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    rig.set_mode(ChatMode::Bridge);
    let bytes = png_bytes();
    let attachment = image_attachment_for("stale-bridge-image", ImageMime::Png, &bytes, None);
    rig.telegram.set_image_file(
        "stale-bridge-image",
        "photos/stale-bridge.png",
        bytes.clone(),
    );

    dispatch_accepted(
        &rig,
        &accepted_image_dated(
            1,
            Some("stale bridge without binding"),
            &attachment,
            base - 1_000,
        ),
    )
    .await;
    rig.drain_outbox().await;

    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(rig.session(), None);
    let keyboard = rig.telegram.last_reply_markup().expect("stale keyboard");
    let key = stale_key(&keyboard);
    assert_eq!(
        permission_pending(&rig, &key).prompt_text,
        "stale bridge without binding"
    );

    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale bridge message");
    rig.drain_outbox().await;

    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some(BRIDGE_NO_SESSION_REPLY)
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(rig.opencode.prompt_requests().is_empty());
    assert_eq!(rig.session(), None);
    assert!(rig.active_runs().is_empty());
    assert!(
        lock_store(&rig.store)
            .queued_prompt_count("ses_unbound")
            .expect("queued count")
            == 0
    );
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base));
}

#[tokio::test]
async fn text_prompts_append_marker_transiently_in_both_modes() {
    let capture = LogCapture::start();
    for (case, mode, session_id, secret) in [
        (
            "bridge",
            ChatMode::Bridge,
            "ses_bound_bridge",
            "SECRET_BRIDGE_TEXT_CONTENT",
        ),
        (
            "pult",
            ChatMode::Pult,
            "ses_bound_pult",
            "SECRET_PULT_TEXT_CONTENT",
        ),
    ] {
        let rig = DialogueRig::new().await;
        rig.set_mode(mode);
        rig.bind_session(session_id);
        rig.handle(1, Some(secret)).await;

        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 1, "{case}");
        assert_eq!(
            prompts[0].target,
            format!("/api/session/{session_id}/prompt"),
            "{case}"
        );
        let body = prompts[0].json();
        let expected = format!("{secret}\n{TELEGRAM_ORIGIN_MARKER}");
        assert_eq!(body["text"], json!(expected), "{case}");
        let text = body["text"].as_str().expect("prompt text");
        assert_eq!(text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1, "{case}");
        assert_eq!(text.lines().last(), Some(TELEGRAM_ORIGIN_MARKER), "{case}");
        assert_eq!(body["delivery"], json!("queue"), "{case}");
        assert_eq!(body["resume"], json!(true), "{case}");
        assert!(rig.opencode.session_create_requests().is_empty(), "{case}");
        assert_eq!(rig.active_runs()[0].session_id, session_id, "{case}");
        assert!(
            lock_store(&rig.store).list_all().expect("inbox").is_empty(),
            "{case}"
        );
        assert!(
            lock_store(&rig.store)
                .list_unconsumed_stale_message_actions()
                .expect("stale actions")
                .is_empty(),
            "{case}"
        );
        let stored_text = lock_store(&rig.store)
            .list_queued_prompts(session_id)
            .expect("queued")
            .into_iter()
            .all(|queued| !queued.prompt_text.contains(TELEGRAM_ORIGIN_MARKER));
        assert!(stored_text, "{case}: marker persisted in queued prompt");
        assert!(
            lock_store(&rig.store)
                .list_all()
                .expect("inbox")
                .iter()
                .all(|row| !format!("{row:?}").contains(TELEGRAM_ORIGIN_MARKER)),
            "{case}: marker persisted in inbox"
        );
    }

    let logs = capture.contents();
    for secret_value in [
        "SECRET_BRIDGE_TEXT_CONTENT",
        "SECRET_PULT_TEXT_CONTENT",
        TELEGRAM_ORIGIN_MARKER,
        TEST_TELEGRAM_TOKEN,
        TEST_OPENCODE_PASSWORD,
    ] {
        assert!(
            !logs.contains(secret_value),
            "log leaked {secret_value}: {logs}"
        );
    }
}

#[tokio::test]
async fn bridge_bound_session_image_and_album_append_marker_exactly_once() {
    let rig = DialogueRig::new().await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_media_bridge");
    let png = png_bytes();
    let jpeg = jpeg_bytes();

    let single = image_attachment_for("bridge-image", ImageMime::Jpeg, &jpeg, None);
    rig.telegram
        .set_image_file("bridge-image", "photos/bridge.jpg", jpeg.clone());
    dispatch_accepted(
        &rig,
        &accepted_image(1, Some("bridge image caption"), &single),
    )
    .await;
    let session_id = "ses_media_bridge";
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    let expected = format!("bridge image caption\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[0].json()["text"], json!(expected));
    assert_eq!(
        prompts[0].json()["text"]
            .as_str()
            .expect("text")
            .matches(TELEGRAM_ORIGIN_MARKER)
            .count(),
        1
    );
    assert_eq!(
        prompts[0].json()["text"]
            .as_str()
            .expect("text")
            .lines()
            .last(),
        Some(TELEGRAM_ORIGIN_MARKER)
    );
    assert_eq!(
        prompts[0].target,
        format!("/api/session/{session_id}/prompt")
    );
    assert!(prompts[0].json()["files"].is_array());
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(
        lock_store(&rig.store)
            .transition_run(1, RunStatus::Done, unix_now_secs() + 1_000)
            .expect("finish image run")
    );

    let captionless = image_attachment_for("bridge-image-2", ImageMime::Png, &png, None);
    rig.telegram
        .set_image_file("bridge-image-2", "photos/bridge-2.png", png.clone());
    dispatch_accepted(&rig, &accepted_image(2, None, &captionless)).await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    let expected = format!("{IMAGE_PROMPT_FALLBACK_TEXT}\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[1].json()["text"], json!(expected));
    assert_eq!(
        prompts[1].json()["text"]
            .as_str()
            .expect("text")
            .matches(TELEGRAM_ORIGIN_MARKER)
            .count(),
        1
    );
    assert!(
        lock_store(&rig.store)
            .transition_run(2, RunStatus::Done, unix_now_secs() + 1_000)
            .expect("finish captionless image run")
    );

    let first = image_attachment_for("bridge-album-1", ImageMime::Png, &png, None);
    let second = image_attachment_for("bridge-album-2", ImageMime::Jpeg, &jpeg, None);
    rig.telegram
        .set_image_file("bridge-album-1", "photos/bridge-album-1.png", png.clone());
    rig.telegram
        .set_image_file("bridge-album-2", "photos/bridge-album-2.jpg", jpeg.clone());
    dispatch_accepted(
        &rig,
        &accepted_album(3, Some("bridge album caption"), &[first, second]),
    )
    .await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 3);
    let expected = format!("bridge album caption\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[2].json()["text"], json!(expected));
    assert_eq!(prompts[2].json()["files"].as_array().map(Vec::len), Some(2));
    assert!(
        lock_store(&rig.store)
            .transition_run(3, RunStatus::Done, unix_now_secs() + 1_000)
            .expect("finish album run")
    );

    let first = image_attachment_for("bridge-album-3", ImageMime::Png, &png, None);
    let second = image_attachment_for("bridge-album-4", ImageMime::Jpeg, &jpeg, None);
    rig.telegram
        .set_image_file("bridge-album-3", "photos/bridge-album-3.png", png.clone());
    rig.telegram
        .set_image_file("bridge-album-4", "photos/bridge-album-4.jpg", jpeg);
    dispatch_accepted(&rig, &accepted_album(4, None, &[first, second])).await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 4);
    let expected = format!("{ALBUM_PROMPT_FALLBACK_TEXT}\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[3].json()["text"], json!(expected));
    assert_eq!(prompts[3].json()["files"].as_array().map(Vec::len), Some(2));
    for request in prompts {
        assert_eq!(request.target, format!("/api/session/{session_id}/prompt"));
        let text = request.json()["text"]
            .as_str()
            .expect("prompt text")
            .to_owned();
        assert_eq!(text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1);
        assert_eq!(text.lines().last(), Some(TELEGRAM_ORIGIN_MARKER));
    }
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(
        lock_store(&rig.store)
            .list_queued_prompts(session_id)
            .expect("queued")
            .is_empty()
    );
    assert!(
        lock_store(&rig.store)
            .list_unconsumed_permission_actions()
            .expect("pending")
            .is_empty()
    );
}

#[tokio::test]
async fn bridge_bound_session_pdf_and_voice_append_marker_at_end_without_files_or_db_text() {
    let extracted = "Extracted bridge PDF body";
    let rig = DialogueRig::with_pdf_extractor(Arc::new(FakePdfExtractor::success(extracted))).await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_doc_bridge");
    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("bridge-pdf", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("bridge-pdf", "documents/bridge.pdf", bytes.clone());

    dispatch_accepted(
        &rig,
        &accepted_pdf(1, Some("/new bridge pdf caption"), &attachment),
    )
    .await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    let expected = format!(
        "/new bridge pdf caption\n\n{PDF_TEXT_BEGIN_DELIMITER}\n{extracted}\n{PDF_TEXT_END_DELIMITER}\n{TELEGRAM_ORIGIN_MARKER}"
    );
    assert_eq!(prompts[0].json()["text"], json!(expected));
    assert!(prompts[0].json().get("files").is_none());
    let text = prompts[0].json()["text"].as_str().expect("text").to_owned();
    assert_eq!(text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1);
    assert_eq!(text.lines().last(), Some(TELEGRAM_ORIGIN_MARKER));
    assert_eq!(prompts[0].target, "/api/session/ses_doc_bridge/prompt");
    assert!(rig.opencode.session_create_requests().is_empty());
    assert!(
        lock_store(&rig.store)
            .transition_run(1, RunStatus::Done, unix_now_secs() + 1_000)
            .expect("finish pdf run")
    );

    let bytes = pdf_bytes();
    let attachment = pdf_attachment_for("bridge-pdf-2", Some(bytes.len() as u64), None);
    rig.telegram
        .set_image_file("bridge-pdf-2", "documents/bridge-2.pdf", bytes);
    dispatch_accepted(&rig, &accepted_pdf(2, None, &attachment)).await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    let expected = format!(
        "{PDF_PROMPT_FALLBACK_TEXT}\n\n{PDF_TEXT_BEGIN_DELIMITER}\n{extracted}\n{PDF_TEXT_END_DELIMITER}\n{TELEGRAM_ORIGIN_MARKER}"
    );
    assert_eq!(prompts[1].json()["text"], json!(expected));
    assert!(prompts[1].json().get("files").is_none());
    assert_eq!(
        prompts[1].json()["text"]
            .as_str()
            .expect("text")
            .matches(TELEGRAM_ORIGIN_MARKER)
            .count(),
        1
    );

    let voice_rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    voice_rig.opencode.set_models(&[voice_model_value()]);
    voice_rig.set_mode(ChatMode::Bridge);
    voice_rig.bind_session("ses_voice_bridge");
    let audio = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(audio.len() as u64), 7);
    voice_rig
        .telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/bridge.ogg", audio);
    let transcript = format!("{VOICE_SECRET_TRANSCRIPT} /mode pult not a command");
    voice_rig.opencode.set_transcription_response(json!({
        "data": { "text": format!("  {transcript} \n") }
    }));
    dispatch_accepted(
        &voice_rig,
        &accepted_voice(3, Some("ignored voice caption"), &voice),
    )
    .await;
    let prompts = voice_rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    let expected = format!("{transcript}\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[0].json()["text"], json!(expected));
    assert!(prompts[0].json().get("files").is_none());
    let text = prompts[0].json()["text"].as_str().expect("text").to_owned();
    assert_eq!(text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1);
    assert_eq!(text.lines().last(), Some(TELEGRAM_ORIGIN_MARKER));
    assert!(!text.contains("ignored voice caption"), "{text}");
    assert_eq!(prompts[0].target, "/api/session/ses_voice_bridge/prompt");
    assert!(voice_rig.opencode.session_create_requests().is_empty());
    assert_eq!(voice_rig.session().as_deref(), Some("ses_voice_bridge"));
    assert!(
        lock_store(&voice_rig.store)
            .list_queued_prompts("ses_voice_bridge")
            .expect("queued")
            .is_empty()
    );
    assert!(
        lock_store(&voice_rig.store)
            .list_unconsumed_permission_actions()
            .expect("pending")
            .is_empty()
    );
}

#[tokio::test]
async fn pult_bound_session_image_pdf_voice_append_marker_exactly_once() {
    let extracted = "Extracted pult PDF body";
    let rig = DialogueRig::with_pdf_extractor(Arc::new(FakePdfExtractor::success(extracted))).await;
    rig.bind_session("ses_pult_media");
    let jpeg = jpeg_bytes();
    let image = image_attachment_for("pult-image", ImageMime::Jpeg, &jpeg, None);
    rig.telegram
        .set_image_file("pult-image", "photos/pult.jpg", jpeg.clone());
    dispatch_accepted(&rig, &accepted_image(1, Some("pult image caption"), &image)).await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    let expected = format!("pult image caption\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[0].json()["text"], json!(expected));
    assert_eq!(prompts[0].target, "/api/session/ses_pult_media/prompt");
    assert_eq!(prompts[0].json()["files"].as_array().map(Vec::len), Some(1));
    assert!(
        lock_store(&rig.store)
            .transition_run(1, RunStatus::Done, unix_now_secs() + 1_000)
            .expect("finish pult image run")
    );

    let pdf_bytes = pdf_bytes();
    let pdf = pdf_attachment_for("pult-pdf", Some(pdf_bytes.len() as u64), None);
    rig.telegram
        .set_image_file("pult-pdf", "documents/pult.pdf", pdf_bytes);
    dispatch_accepted(&rig, &accepted_pdf(2, Some("pult pdf caption"), &pdf)).await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    let expected = format!(
        "pult pdf caption\n\n{PDF_TEXT_BEGIN_DELIMITER}\n{extracted}\n{PDF_TEXT_END_DELIMITER}\n{TELEGRAM_ORIGIN_MARKER}"
    );
    assert_eq!(prompts[1].json()["text"], json!(expected));
    assert!(prompts[1].json().get("files").is_none());

    let voice_rig = DialogueRig::with_voice_model(Some(VOICE_MODEL_REF)).await;
    voice_rig.opencode.set_models(&[voice_model_value()]);
    voice_rig.bind_session("ses_pult_voice");
    let audio = voice_bytes();
    let voice = voice_attachment_for(VOICE_SECRET_FILE_ID, Some(audio.len() as u64), 7);
    voice_rig
        .telegram
        .set_image_file(VOICE_SECRET_FILE_ID, "voice/pult.ogg", audio);
    let transcript = format!("{VOICE_SECRET_TRANSCRIPT} pult voice");
    voice_rig.opencode.set_transcription_response(json!({
        "data": { "text": format!("  {transcript} \n") }
    }));
    dispatch_accepted(
        &voice_rig,
        &accepted_voice(3, Some("ignored pult caption"), &voice),
    )
    .await;
    let prompts = voice_rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    let expected = format!("{transcript}\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[0].json()["text"], json!(expected));
    assert!(prompts[0].json().get("files").is_none());
    let text = prompts[0].json()["text"].as_str().expect("text").to_owned();
    assert_eq!(text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1);
    assert_eq!(text.lines().last(), Some(TELEGRAM_ORIGIN_MARKER));
    assert_eq!(prompts[0].target, "/api/session/ses_pult_voice/prompt");
}

#[tokio::test]
async fn bridge_commands_and_unknown_slashes_stay_daemon_static_and_captions_are_prompts() {
    let rig = DialogueRig::new().await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_cmd_bridge");

    rig.handle(1, Some("/projects")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[0],
        format!("{PROJECTS_HEADER}\n- {PROJECT_NAME} (current)")
    );
    rig.handle(2, Some("/status")).await;
    assert!(rig.telegram.sent_non_marker_texts()[1].contains("Mode: bridge\n"));
    rig.handle(3, Some("/mode")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[2], "Mode: bridge.");
    rig.handle(4, Some("/unknown")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[3],
        UNKNOWN_COMMAND_REPLY
    );
    rig.handle(5, Some("/START")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[4],
        UNKNOWN_COMMAND_REPLY
    );
    rig.handle(6, Some("/mode bridge extra")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[5], MODE_USAGE_REPLY);
    rig.handle(7, Some("/mode telegram")).await;
    assert_eq!(
        rig.telegram.sent_non_marker_texts()[6],
        MODE_INVALID_ARGUMENT_REPLY
    );

    assert!(rig.opencode.prompt_requests().is_empty());
    assert!(rig.opencode.session_create_requests().is_empty());
    assert_eq!(rig.session().as_deref(), Some("ses_cmd_bridge"));
    let replies_before = rig.telegram.sent_non_marker_texts().len();

    let bytes = jpeg_bytes();
    let attachment = image_attachment_for("bridge-caption-image", ImageMime::Jpeg, &bytes, None);
    rig.telegram
        .set_image_file("bridge-caption-image", "photos/caption.jpg", bytes);
    dispatch_accepted(
        &rig,
        &accepted_image(8, Some("/new /mode pult caption"), &attachment),
    )
    .await;

    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("/new /mode pult caption\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert!(rig.opencode.session_create_requests().is_empty());
    assert_eq!(rig.session().as_deref(), Some("ses_cmd_bridge"));
    assert_eq!(
        rig.telegram.sent_non_marker_texts().len(),
        replies_before,
        "caption must not produce another command reply"
    );
    assert_eq!(
        lock_store(&rig.store)
            .get_mode(CHAT_ID)
            .expect("mode unchanged"),
        ChatMode::Bridge
    );
}

#[tokio::test]
async fn bridge_busy_queue_and_interrupt_preserve_bound_session_and_apply_marker_at_dispatch() {
    let rig = DialogueRig::new().await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_busy_bridge");
    rig.handle(1, Some("first bridge")).await;
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    rig.handle(2, Some("second bridge")).await;
    assert_eq!(rig.telegram.sent_non_marker_texts()[0], BUSY_SESSION_REPLY);
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.prompt_text, "second bridge");
    assert_eq!(pending.session_id.as_deref(), Some("ses_busy_bridge"));

    let queue = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&queue)
        .await
        .expect("queue bridge prompt");
    rig.drain_outbox().await;
    let queued = lock_store(&rig.store)
        .list_queued_prompts("ses_busy_bridge")
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt_text, "second bridge");
    assert!(!queued[0].prompt_text.contains(TELEGRAM_ORIGIN_MARKER));
    assert_eq!(rig.opencode.prompt_requests().len(), 1);

    rig.opencode.set_messages(
        "ses_busy_bridge",
        success_messages_for_prompt(&first_prompt_id),
    );
    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.succeeded",
            "ses_busy_bridge",
        ))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(prompts[1].target, "/api/session/ses_busy_bridge/prompt");
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("second bridge\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(rig.active_runs()[0].id, 2);
    assert_eq!(
        lock_store(&rig.store)
            .queued_prompt_count("ses_busy_bridge")
            .expect("count"),
        0
    );

    // Interrupt-and-send in bridge mode targets the same bound session.
    let rig = DialogueRig::new().await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_interrupt_bridge");
    rig.handle(1, Some("slow bridge")).await;
    rig.handle(2, Some("urgent bridge")).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, INTERRUPT_BUTTON_TEXT)
        .strip_prefix("x:")
        .expect("interrupt prefix")
        .to_owned();
    let interrupt = accepted_callback(CallbackAction::InterruptAndSend, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&interrupt)
        .await
        .expect("interrupt bridge prompt");
    rig.drain_outbox().await;
    let interrupts = rig.opencode.interrupt_requests();
    assert_eq!(interrupts.len(), 1);
    assert_eq!(
        interrupts[0].target,
        "/api/session/ses_interrupt_bridge/interrupt?resume=false"
    );
    let queued = lock_store(&rig.store)
        .list_queued_prompts("ses_interrupt_bridge")
        .expect("queued");
    assert_eq!(queued.len(), 1);
    assert_eq!(queued[0].prompt_text, "urgent bridge");
    assert!(!queued[0].prompt_text.contains(TELEGRAM_ORIGIN_MARKER));

    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.interrupted",
            "ses_interrupt_bridge",
        ))
        .await
        .expect("interrupted event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Aborted);
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    assert_eq!(
        prompts[1].json()["text"],
        json!(format!("urgent bridge\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(rig.active_runs()[0].id, 2);
    assert!(rig.opencode.session_create_requests().is_empty());
}

#[tokio::test]
async fn queued_prompt_marker_is_appended_once_after_mode_switch_in_both_directions() {
    // Queued while bridge, dispatched after switching to pult: still one marker.
    let rig = DialogueRig::new().await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_queue_mode");
    rig.handle(1, Some("first bridge")).await;
    rig.handle(2, Some("queued while bridge")).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let queue = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue.handle_callback(&queue).await.expect("queue");
    rig.drain_outbox().await;
    assert_eq!(
        lock_store(&rig.store)
            .list_queued_prompts("ses_queue_mode")
            .expect("queued")[0]
            .prompt_text,
        "queued while bridge"
    );
    rig.handle(3, Some("/mode pult")).await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some("Mode: pult.")
    );
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    rig.opencode.set_messages(
        "ses_queue_mode",
        success_messages_for_prompt(&first_prompt_id),
    );
    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.succeeded",
            "ses_queue_mode",
        ))
        .await
        .expect("success");
    rig.drain_outbox().await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    let queued_body = prompts[1].json();
    let queued_text = queued_body["text"].as_str().expect("queued text");
    assert_eq!(
        queued_text,
        format!("queued while bridge\n{TELEGRAM_ORIGIN_MARKER}")
    );
    assert_eq!(queued_text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1);

    // Queued while pult, dispatched after switching to bridge: still one marker.
    let rig = DialogueRig::new().await;
    rig.bind_session("ses_queue_pult");
    rig.handle(1, Some("first pult")).await;
    assert_eq!(
        rig.opencode.prompt_requests()[0].json()["text"],
        json!(format!("first pult\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    rig.handle(2, Some("queued while pult")).await;
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue prefix")
        .to_owned();
    let queue = accepted_callback(CallbackAction::Queue, &key, OWNER_ID, CHAT_ID);
    rig.dialogue.handle_callback(&queue).await.expect("queue");
    rig.drain_outbox().await;
    assert_eq!(
        lock_store(&rig.store)
            .list_queued_prompts("ses_queue_pult")
            .expect("queued")[0]
            .prompt_text,
        "queued while pult"
    );
    rig.handle(3, Some("/mode bridge")).await;
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some("Mode: bridge.")
    );
    let first_prompt_id = rig.run(1).prompt_message_id.expect("first prompt id");
    rig.opencode.set_messages(
        "ses_queue_pult",
        success_messages_for_prompt(&first_prompt_id),
    );
    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.succeeded",
            "ses_queue_pult",
        ))
        .await
        .expect("success");
    rig.drain_outbox().await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 2);
    let queued_body = prompts[1].json();
    let queued_text = queued_body["text"].as_str().expect("queued text");
    assert_eq!(
        queued_text,
        format!("queued while pult\n{TELEGRAM_ORIGIN_MARKER}")
    );
    assert_eq!(queued_text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1);
}

#[tokio::test]
async fn bridge_bound_session_stale_send_adds_marker_and_discard_does_not_prompt() {
    let base = unix_now_secs();
    let clock = TestClock::new(base);
    let rig = DialogueRig::with_stale_clock(300, 300, clock).await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_stale_bridge");

    dispatch_accepted(
        &rig,
        &accepted_update_dated(
            1,
            OWNER_ID,
            CHAT_ID,
            Some("stale bridge send"),
            base - 1_000,
        ),
    )
    .await;
    rig.drain_outbox().await;
    assert!(rig.opencode.prompt_requests().is_empty());
    let keyboard = rig.telegram.last_reply_markup().expect("stale keyboard");
    let key = stale_key(&keyboard);
    let confirm = accepted_callback(CallbackAction::StaleMessageConfirm, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&confirm)
        .await
        .expect("confirm stale send");
    rig.drain_outbox().await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("stale bridge send\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    assert_eq!(prompts[0].target, "/api/session/ses_stale_bridge/prompt");
    assert!(rig.opencode.session_create_requests().is_empty());
    assert_eq!(rig.active_runs()[0].status, RunStatus::Running);
    assert!(
        lock_store(&rig.store)
            .transition_run(1, RunStatus::Done, base + 1_000)
            .expect("finish stale run")
    );

    dispatch_accepted(
        &rig,
        &accepted_update_dated(
            2,
            OWNER_ID,
            CHAT_ID,
            Some("stale bridge discard"),
            base - 1_000,
        ),
    )
    .await;
    rig.drain_outbox().await;
    let keyboard = rig.telegram.last_reply_markup().expect("discard keyboard");
    let key = stale_key(&keyboard);
    let discard = accepted_callback(CallbackAction::StaleMessageDiscard, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&discard)
        .await
        .expect("discard stale message");
    rig.drain_outbox().await;
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(rig.active_runs().is_empty());
    assert_eq!(permission_pending(&rig, &key).consumed_at, Some(base));
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_STALE_DISCARDED_REPLY)
    );
}

#[tokio::test]
async fn bridge_permissions_and_outbox_final_answer_match_pult_semantics() {
    let rig = DialogueRig::new().await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_perm_bridge");
    rig.handle(1, Some("bridge permission run")).await;
    let prompt_id = rig.run(1).prompt_message_id.expect("prompt id");

    let event = permission_asked_event(
        "per_bridge",
        "ses_perm_bridge",
        "shell",
        &["echo bridge-permission"],
        &["echo *"],
    );
    rig.dialogue
        .handle_server_event(&event)
        .await
        .expect("permission asked");
    let keyboard = rig
        .telegram
        .last_reply_markup()
        .expect("permission keyboard");
    let key = button_data(&keyboard, PERMISSION_ONCE_BUTTON_TEXT)
        .strip_prefix("po:")
        .expect("po prefix")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.session_id.as_deref(), Some("ses_perm_bridge"));
    assert_eq!(pending.kind, PENDING_ACTION_KIND_PERMISSION_CHOICE);

    let callback = accepted_callback(CallbackAction::PermissionOnce, &key, OWNER_ID, CHAT_ID);
    rig.dialogue
        .handle_callback(&callback)
        .await
        .expect("permission once");
    rig.drain_outbox().await;
    let replies = rig.opencode.permission_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        rig.telegram
            .answer_callback_requests()
            .last()
            .expect("answer")["text"],
        json!(CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY)
    );
    assert!(permission_pending(&rig, &key).consumed_at.is_some());

    rig.opencode
        .set_messages("ses_perm_bridge", success_messages_for_prompt(&prompt_id));
    rig.dialogue
        .handle_server_event(&execution_event(
            "session.execution.succeeded",
            "ses_perm_bridge",
        ))
        .await
        .expect("success event");
    rig.drain_outbox().await;
    assert_eq!(rig.run(1).status, RunStatus::Done);
    assert!(rig.active_runs().is_empty());
    let sent = rig.telegram.sent_non_marker_texts();
    assert!(
        sent.iter().any(|text| text == FINAL_ANSWER),
        "outbox must deliver final answer: {sent:?}"
    );
    assert!(
        sent.iter()
            .all(|text| !text.contains(TELEGRAM_ORIGIN_MARKER)),
        "outbox replies must not include prompt marker: {sent:?}"
    );
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    assert_eq!(
        prompts[0].json()["text"],
        json!(format!("bridge permission run\n{TELEGRAM_ORIGIN_MARKER}"))
    );
    let counts = lock_store(&rig.store)
        .outbox_counts()
        .expect("outbox counts");
    assert_eq!(counts.pending, 0);
    assert_eq!(counts.sending, 0);
    for item in lock_store(&rig.store).list_outbox().expect("outbox") {
        assert!(item.payload.is_none());
        assert!(item.fallback_payload.is_none());
        assert!(item.caption.is_none());
    }
}

#[tokio::test]
async fn bridge_forms_receive_text_answers_without_prompt_marker_or_media_routing() {
    let rig = DialogueRig::new().await;
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_form_bridge");
    rig.handle(1, Some("bridge form run")).await;
    let session_id = "ses_form_bridge";

    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_bridge",
            session_id,
            "Bridge question",
            json!([form_field("q0", "Answer", None, json!([]), true)]),
        ))
        .await
        .expect("form created");
    let keyboard = rig.telegram.last_reply_markup().expect("form keyboard");
    let key = form_cancel_key(&keyboard);
    let action = form_action_for(&rig, &key);
    assert_eq!(action.kind, PENDING_ACTION_KIND_FORM_CHOICE);
    assert_eq!(action.session_id.as_deref(), Some(session_id));

    rig.handle(2, Some("form answer via bridge")).await;
    let replies = rig.opencode.form_reply_requests();
    assert_eq!(replies.len(), 1);
    assert_eq!(
        replies[0].json(),
        json!({ "answer": { "q0": "form answer via bridge" } })
    );
    assert_eq!(form_pending(&rig, "frm_bridge").status, FormStatus::Settled);
    assert!(
        rig.telegram
            .sent_non_marker_texts()
            .iter()
            .any(|text| text == FORM_ANSWER_SUBMITTED_NOTICE)
    );
    assert_eq!(rig.opencode.prompt_requests().len(), 1);
    assert!(
        !rig.opencode.prompt_requests()[0].json()["text"]
            .as_str()
            .unwrap_or_default()
            .contains("form answer via bridge")
    );

    // Media captions bypass form routing and remain prompt text with a marker.
    rig.dialogue
        .handle_server_event(&form_created_event(
            "frm_bridge_media",
            session_id,
            "Second question",
            json!([form_field("q0", "Answer", None, json!([]), true)]),
        ))
        .await
        .expect("second form created");
    assert_eq!(
        form_pending(&rig, "frm_bridge_media").status,
        FormStatus::Active
    );
    let bytes = jpeg_bytes();
    let attachment = image_attachment_for("bridge-form-image", ImageMime::Jpeg, &bytes, None);
    rig.telegram
        .set_image_file("bridge-form-image", "photos/form.jpg", bytes);
    dispatch_accepted(
        &rig,
        &accepted_image(3, Some("/status not a form answer"), &attachment),
    )
    .await;
    rig.drain_outbox().await;
    let prompts = rig.opencode.prompt_requests();
    assert_eq!(
        prompts.len(),
        1,
        "media caption is busy/prompt input, not a form answer or command"
    );
    assert_eq!(
        rig.telegram
            .sent_non_marker_texts()
            .last()
            .map(String::as_str),
        Some(BUSY_SESSION_REPLY)
    );
    let keyboard = rig.telegram.last_reply_markup().expect("busy keyboard");
    let key = button_data(&keyboard, QUEUE_BUTTON_TEXT)
        .strip_prefix("q:")
        .expect("queue key")
        .to_owned();
    let pending = permission_pending(&rig, &key);
    assert_eq!(pending.prompt_text, "/status not a form answer");
    assert!(!pending.prompt_text.contains(TELEGRAM_ORIGIN_MARKER));
    assert_eq!(
        form_pending(&rig, "frm_bridge_media").status,
        FormStatus::Active
    );
    assert!(rig.telegram.get_file_requests().is_empty());
    assert!(rig.telegram.file_download_requests().is_empty());
    assert!(rig.opencode.session_create_requests().is_empty());
}

#[test]
fn alias_and_switch_marker_helpers_are_exact_bounded_and_pathless() {
    assert_eq!(SHORT_SESSION_ID_CHARS, 8);
    assert_eq!(short_session_id("ses_1234567890abcdef"), "ses_1234");
    assert_eq!(short_session_id("ses_abc"), "ses_abc");
    assert_eq!(short_session_id(""), "");
    assert_eq!(
        switch_marker_text("ghostlink", Some("work"), Some("ses_1234567890")),
        "─── переключено на ghostlink / work ───"
    );
    assert_eq!(
        switch_marker_text("ghostlink", None, Some("ses_1234567890")),
        "─── переключено на ghostlink / ses_1234 ───"
    );
    assert_eq!(
        switch_marker_text("ghostlink", None, None),
        "─── переключено на ghostlink / none ───"
    );
    assert_eq!(
        switch_marker_text("ghostlink", Some(""), Some("ses_1234567890")),
        "─── переключено на ghostlink / ses_1234 ───"
    );
    assert_eq!(
        switch_marker_text("ghostlink", Some(""), None),
        "─── переключено на ghostlink / none ───"
    );
    assert_eq!(SWITCH_MARKER_NONE_LABEL, "none");
    assert_eq!(
        format!("{SWITCH_MARKER_PREFIX}ghostlink / none{SWITCH_MARKER_SUFFIX}"),
        "─── переключено на ghostlink / none ───"
    );
    let marker = switch_marker_text(PROJECT_NAME, Some("work"), Some("ses_secret_full_id"));
    assert_eq!(marker, "─── переключено на ghostlink / work ───");
    assert!(!marker.contains(PROJECT_DIR));
    assert!(!marker.contains("ses_secret_full_id"));
    assert!(!marker.contains("Secret Title"));
}

#[tokio::test]
async fn malformed_alias_commands_are_static_without_echo_backend_or_markers() {
    let rig = DialogueRig::new().await;
    let cases = [
        ("/alias", ALIAS_USAGE_REPLY),
        ("/alias work a b", ALIAS_USAGE_REPLY),
        ("/alias Work", ALIAS_INVALID_ARGUMENT_REPLY),
        ("/alias _work", ALIAS_INVALID_ARGUMENT_REPLY),
        ("/alias -work", ALIAS_INVALID_ARGUMENT_REPLY),
        ("/alias work!", ALIAS_INVALID_ARGUMENT_REPLY),
        ("/alias work ../etc", ALIAS_INVALID_ARGUMENT_REPLY),
        ("/alias work ses.bad", ALIAS_INVALID_ARGUMENT_REPLY),
        ("/alias@bad-name work", UNKNOWN_COMMAND_REPLY),
        ("/ALIAS work", UNKNOWN_COMMAND_REPLY),
        ("/aliases extra", UNEXPECTED_ARGUMENTS_REPLY),
        ("/unalias", UNALIAS_USAGE_REPLY),
        ("/unalias Work", UNALIAS_INVALID_ARGUMENT_REPLY),
        ("/unalias work extra", UNALIAS_USAGE_REPLY),
        ("/unalias _work", UNALIAS_INVALID_ARGUMENT_REPLY),
    ];
    for (index, (text, expected)) in cases.into_iter().enumerate() {
        rig.handle(index as i64 + 1, Some(text)).await;
        assert_eq!(
            rig.telegram.sent_texts().last().map(String::as_str),
            Some(expected),
            "unexpected reply for {text:?}"
        );
    }
    let sent = rig.telegram.sent_texts();
    assert_eq!(sent.len(), cases.len());
    assert!(
        sent.iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX)),
        "{sent:?}"
    );
    for reply in &sent {
        for raw in [
            "Work",
            "_work",
            "-work",
            "work!",
            "../etc",
            "ses.bad",
            "bad-name",
            PROJECT_DIR,
        ] {
            assert!(!reply.contains(raw), "raw argument leaked: {reply}");
        }
    }
    assert!(rig.opencode.requests().is_empty());
    assert!(rig.active_runs().is_empty());
    assert_eq!(rig.session(), None);
    assert!(
        lock_store(&rig.store)
            .list_aliases(CHAT_ID)
            .expect("aliases")
            .is_empty()
    );
}

#[tokio::test]
async fn alias_saves_bound_and_explicit_targets_validates_exactly_and_allows_active_run() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    let mut archived = mock_session("ses_archived", "Archived Secret Title", Some(PROJECT_DIR));
    archived["archived"] = json!(true);
    let mut archived_time = mock_session(
        "ses_archived_time",
        "Archived Time Secret Title",
        Some(PROJECT_DIR),
    );
    archived_time["time"] = json!({ "created": 1, "updated": 2, "archived": 3 });
    rig.opencode.set_sessions(&[
        mock_session("ses_bound", "Bound Secret Title", Some(PROJECT_DIR)),
        mock_session("ses_explicit", "Explicit Secret Title", Some(PROJECT_DIR)),
        archived,
        archived_time,
        mock_session(
            "ses_wrong",
            "Wrong Secret Title",
            Some("/tmp/other-project"),
        ),
        mock_session("ses_noloc", "No Location Secret Title", None),
        mock_session(
            "ses_mismatch",
            "Mismatch Secret Title",
            Some("/tmp/ghostlink-test-project/../ghostlink-test-project"),
        ),
    ]);

    let run = rig.prepare_active_run(CHAT_ID, "ses_bound", "msg_alias_active");
    rig.handle(1, Some("/alias work")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("{ALIAS_SET_PREFIX}work (ses_boun).")]
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "work")
            .expect("resolve alias"),
        Some("ses_bound".to_owned())
    );
    assert_eq!(rig.session().as_deref(), Some("ses_bound"));
    assert_eq!(rig.run(run.id).status, RunStatus::Running);
    assert_eq!(rig.opencode.session_create_requests().len(), 0);
    assert_eq!(rig.opencode.session_get_requests().len(), 1);

    rig.handle(2, Some("/alias work")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_ALREADY_SET_PREFIX}work (ses_boun).").as_str())
    );
    assert_eq!(
        lock_store(&rig.store)
            .list_aliases(CHAT_ID)
            .expect("aliases")
            .len(),
        1
    );
    assert_eq!(rig.session().as_deref(), Some("ses_bound"));
    assert_eq!(rig.run(run.id).status, RunStatus::Running);

    rig.handle(3, Some("/alias home")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_UPDATED_PREFIX}home (ses_boun).").as_str())
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "work")
            .expect("old alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "home")
            .expect("new alias"),
        Some("ses_bound".to_owned())
    );
    assert_eq!(rig.session().as_deref(), Some("ses_bound"));

    rig.handle(4, Some("/alias other ses_explicit")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_SET_PREFIX}other (ses_expl).").as_str())
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "other")
            .expect("explicit alias"),
        Some("ses_explicit".to_owned())
    );
    assert_eq!(rig.session().as_deref(), Some("ses_bound"));
    assert_eq!(rig.run(run.id).status, RunStatus::Running);
    assert_eq!(rig.opencode.session_get_requests().len(), 4);

    rig.opencode.fail_session_get_for("ses_err", 500);
    for (index, (text, expected)) in [
        ("/alias miss ses_missing", ALIAS_SESSION_NOT_FOUND_REPLY),
        ("/alias err ses_err", ALIAS_SESSION_FAILED_REPLY),
        ("/alias arch ses_archived", ALIAS_SESSION_ARCHIVED_REPLY),
        (
            "/alias archtime ses_archived_time",
            ALIAS_SESSION_ARCHIVED_REPLY,
        ),
        ("/alias wrong ses_wrong", ALIAS_WRONG_PROJECT_REPLY),
        ("/alias noloc ses_noloc", ALIAS_WRONG_PROJECT_REPLY),
        ("/alias mismatch ses_mismatch", ALIAS_WRONG_PROJECT_REPLY),
    ]
    .into_iter()
    .enumerate()
    {
        rig.handle(10 + index as i64, Some(text)).await;
        assert_eq!(
            rig.telegram.sent_texts().last().map(String::as_str),
            Some(expected),
            "unexpected reply for {text:?}"
        );
    }
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "miss")
            .expect("no alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "err")
            .expect("no alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "arch")
            .expect("no alias"),
        None
    );
    assert_eq!(rig.session().as_deref(), Some("ses_bound"));

    {
        lock_store(&rig.store)
            .set_session(CHAT_ID, "ses_missing")
            .expect("bind missing");
    }
    rig.handle(30, Some("/alias boundmiss")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(ALIAS_SESSION_NOT_FOUND_REPLY)
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "boundmiss")
            .expect("no alias"),
        None
    );
    assert_eq!(rig.session().as_deref(), Some("ses_missing"));

    let replies = rig.telegram.sent_texts();
    assert_eq!(replies.len(), 12);
    assert!(
        replies
            .iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX))
    );
    for reply in &replies {
        for secret in [
            PROJECT_DIR,
            SECOND_PROJECT_DIR,
            "/tmp/other-project",
            "Secret Title",
            "ses_missing",
            "ses_explicit",
        ] {
            assert!(!reply.contains(secret), "leaked {secret}: {reply}");
        }
    }
}

#[tokio::test]
async fn alias_without_bound_session_and_bound_invalid_targets_are_static() {
    let rig = DialogueRig::new().await;
    let mut archived = mock_session("ses_arch", "Archived", Some(PROJECT_DIR));
    archived["archived"] = json!(true);
    rig.opencode.set_sessions(&[
        mock_session("ses_ok", "OK", Some(PROJECT_DIR)),
        archived,
        mock_session("ses_wrong", "Wrong", Some("/tmp/other-project")),
    ]);

    rig.handle(1, Some("/alias work")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![ALIAS_NO_SESSION_REPLY.to_owned()]
    );
    assert!(rig.opencode.requests().is_empty());
    assert!(
        lock_store(&rig.store)
            .list_aliases(CHAT_ID)
            .expect("aliases")
            .is_empty()
    );
    assert_eq!(rig.session(), None);

    rig.handle(2, Some("/alias target ses_ok")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_SET_PREFIX}target (ses_ok).").as_str())
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "target")
            .expect("alias"),
        Some("ses_ok".to_owned())
    );
    assert_eq!(rig.session(), None);
    assert_eq!(rig.opencode.session_get_requests().len(), 1);

    for (index, (session_id, command, expected)) in [
        ("ses_arch", "/alias arch", ALIAS_SESSION_ARCHIVED_REPLY),
        ("ses_wrong", "/alias wrong", ALIAS_WRONG_PROJECT_REPLY),
        (
            "ses_missing",
            "/alias missing",
            ALIAS_SESSION_NOT_FOUND_REPLY,
        ),
        ("ses_ok", "/alias ok", "ok"),
    ]
    .into_iter()
    .enumerate()
    {
        {
            lock_store(&rig.store)
                .set_session(CHAT_ID, session_id)
                .expect("bind session");
        }
        rig.handle(10 + index as i64, Some(command)).await;
        let reply = rig.telegram.sent_texts().last().cloned().expect("reply");
        if expected == "ok" {
            assert_eq!(reply, format!("{ALIAS_UPDATED_PREFIX}ok (ses_ok)."));
        } else {
            assert_eq!(reply, expected);
        }
        assert_eq!(rig.session().as_deref(), Some(session_id));
    }
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "arch")
            .expect("alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "wrong")
            .expect("alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "missing")
            .expect("alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "ok")
            .expect("alias"),
        Some("ses_ok".to_owned())
    );
    let replies = rig.telegram.sent_texts();
    assert_eq!(replies.len(), 6);
    assert!(
        replies
            .iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX))
    );
    for reply in &replies {
        assert!(!reply.contains(PROJECT_DIR), "{reply}");
        assert!(!reply.contains("/tmp/other-project"), "{reply}");
    }
}

#[tokio::test]
async fn alias_commands_without_trusted_projects_reply_safely() {
    let rig = DialogueRig::with_projects(BTreeMap::new(), 300).await;
    rig.handle(1, Some("/alias work")).await;
    rig.handle(2, Some("/alias work ses_x")).await;
    rig.handle(3, Some("/aliases")).await;
    rig.handle(4, Some("/unalias work")).await;
    let sent = rig.telegram.sent_texts();
    assert_eq!(sent[0], NO_PROJECTS_REPLY);
    assert_eq!(sent[1], NO_PROJECTS_REPLY);
    assert_eq!(sent[2], ALIASES_EMPTY_REPLY);
    assert_eq!(sent[3], format!("{ALIAS_NOT_FOUND_PREFIX}work."));
    assert!(
        sent.iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX))
    );
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(rig.session(), None);
}

#[tokio::test]
async fn alias_collisions_cross_project_duplicates_are_static_without_binding_change() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.opencode.set_sessions(&[
        mock_session("ses_a", "Secret A", Some(PROJECT_DIR)),
        mock_session("ses_b", "Secret B", Some(PROJECT_DIR)),
        mock_session("ses_cross", "Secret Cross", Some(PROJECT_DIR)),
    ]);
    {
        let store = lock_store(&rig.store);
        store
            .upsert_alias(CHAT_ID, SECOND_PROJECT_NAME, "ses_cross", "crossold")
            .expect("seed other-project alias");
    }

    rig.handle(1, Some("/alias shared ses_a")).await;
    rig.handle(2, Some("/alias shared ses_b")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(ALIAS_CONFLICT_REPLY)
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "shared")
            .expect("alias"),
        Some("ses_a".to_owned())
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "shared")
            .expect("alias"),
        Some("ses_a".to_owned())
    );

    rig.handle(3, Some("/alias shared ses_a")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_ALREADY_SET_PREFIX}shared (ses_a).").as_str())
    );

    rig.handle(4, Some("/alias renamed ses_a")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_UPDATED_PREFIX}renamed (ses_a).").as_str())
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "shared")
            .expect("old alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "renamed")
            .expect("new alias"),
        Some("ses_a".to_owned())
    );

    rig.handle(5, Some("/alias crossold ses_b")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(ALIAS_CONFLICT_REPLY)
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "crossold")
            .expect("no alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, SECOND_PROJECT_NAME, "crossold")
            .expect("other project alias"),
        Some("ses_cross".to_owned())
    );

    rig.handle(6, Some("/alias newcross ses_cross")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(ALIAS_CONFLICT_REPLY)
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "newcross")
            .expect("no alias"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, SECOND_PROJECT_NAME, "crossold")
            .expect("other project alias"),
        Some("ses_cross".to_owned())
    );
    assert_eq!(rig.session(), None);
    let replies = rig.telegram.sent_texts();
    assert_eq!(replies.len(), 6);
    assert!(
        replies
            .iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX))
    );
    for reply in &replies {
        for secret in [PROJECT_DIR, SECOND_PROJECT_DIR, "Secret", "ses_cross"] {
            assert!(!reply.contains(secret), "leaked {secret}: {reply}");
        }
    }
}

#[tokio::test]
async fn aliases_lists_chat_scoped_across_projects_bounded_and_empty() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.handle(1, Some("/aliases")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![ALIASES_EMPTY_REPLY.to_owned()]
    );

    {
        let store = lock_store(&rig.store);
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_hiddenfull", "alpha")
            .expect("alias");
        store
            .upsert_alias(
                CHAT_ID,
                SECOND_PROJECT_NAME,
                "ses_abcdefghijklmnop",
                "second",
            )
            .expect("alias");
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_1234567890abcdef", "work")
            .expect("alias");
        store
            .upsert_alias(CHAT_ID, "removed-project", "ses_removed", "removedalias")
            .expect("alias");
        store
            .upsert_alias(OTHER_CHAT_ID, PROJECT_NAME, "ses_otherchat", "otherchat")
            .expect("alias");
    }
    rig.handle(2, Some("/aliases")).await;
    let reply = rig.telegram.sent_texts().last().cloned().expect("aliases");
    let lines: Vec<&str> = reply.lines().collect();
    assert_eq!(
        lines,
        vec![
            ALIASES_HEADER,
            "- ghostlink / alpha (ses_hidd)",
            "- second / second (ses_abcd)",
            "- ghostlink / work (ses_1234)",
        ]
    );
    for hidden in [
        "ses_hiddenfull",
        "ses_abcdefghijklmnop",
        "ses_1234567890abcdef",
        "removedalias",
        "otherchat",
        PROJECT_DIR,
        SECOND_PROJECT_DIR,
    ] {
        assert!(!reply.contains(hidden), "leaked {hidden}: {reply}");
    }
    assert!(!reply.contains(SWITCH_MARKER_PREFIX));

    let bounded = DialogueRig::new().await;
    {
        let store = lock_store(&bounded.store);
        for index in 0..(ALIAS_LIST_LIMIT + 5) {
            let alias = format!("alias-{index:02}");
            let session_id = format!("ses_limit_{index:02}_xxxxxxxx");
            store
                .upsert_alias(CHAT_ID, PROJECT_NAME, &session_id, &alias)
                .expect("bounded alias");
        }
    }
    bounded.handle(1, Some("/aliases")).await;
    let reply = bounded
        .telegram
        .sent_texts()
        .last()
        .cloned()
        .expect("bounded aliases");
    let lines: Vec<&str> = reply.lines().collect();
    assert_eq!(lines.len(), 1 + ALIAS_LIST_LIMIT + 1);
    assert_eq!(lines[0], ALIASES_HEADER);
    assert!(lines[1].contains("alias-00"));
    assert!(lines[ALIAS_LIST_LIMIT].contains("alias-49"));
    assert_eq!(lines.last().copied(), Some("… and 5 more aliases."));
    assert!(!reply.contains("alias-50"));
    assert!(!reply.contains("alias-54"));
    assert!(!reply.contains(SWITCH_MARKER_PREFIX));
    assert!(!reply.contains(PROJECT_DIR));
}

#[tokio::test]
async fn unalias_deletes_chat_scoped_alias_without_binding_change() {
    let rig = DialogueRig::new().await;
    {
        let store = lock_store(&rig.store);
        store
            .set_session(CHAT_ID, "ses_keep")
            .expect("bind session");
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_keep", "work")
            .expect("alias");
        store
            .upsert_alias(OTHER_CHAT_ID, PROJECT_NAME, "ses_other", "work")
            .expect("other chat alias");
    }

    rig.handle(1, Some("/unalias work")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("{ALIAS_REMOVED_PREFIX}work.")]
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(CHAT_ID, PROJECT_NAME, "work")
            .expect("alias gone"),
        None
    );
    assert_eq!(
        lock_store(&rig.store)
            .resolve_alias(OTHER_CHAT_ID, PROJECT_NAME, "work")
            .expect("other chat alias intact"),
        Some("ses_other".to_owned())
    );
    assert_eq!(rig.session().as_deref(), Some("ses_keep"));

    rig.handle(2, Some("/unalias work")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_NOT_FOUND_PREFIX}work.").as_str())
    );
    assert_eq!(rig.session().as_deref(), Some("ses_keep"));

    {
        let store = lock_store(&rig.store);
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_keep", "busy")
            .expect("alias");
    }
    let run = rig.prepare_active_run(CHAT_ID, "ses_keep", "msg_unalias_active");
    rig.handle(3, Some("/unalias busy")).await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("{ALIAS_REMOVED_PREFIX}busy.").as_str())
    );
    assert_eq!(rig.session().as_deref(), Some("ses_keep"));
    assert_eq!(rig.run(run.id).status, RunStatus::Running);
    let replies = rig.telegram.sent_texts();
    assert_eq!(replies.len(), 3);
    assert!(
        replies
            .iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX))
    );
    assert!(rig.opencode.requests().is_empty());
}

#[test]
fn alias_store_error_replies_are_static_and_never_echo_store_details() {
    let errors = [
        StoreError::InvalidData("corrupt alias row /tmp/SECRET_PATH"),
        StoreError::InvalidInput("collision /tmp/SECRET_PATH"),
        StoreError::ActiveRunExists {
            session_id: "ses_SECRET_ID".to_owned(),
        },
        StoreError::SenderIdOutOfRange,
    ];
    for error in &errors {
        let save = alias_save_store_reply(error);
        let unalias = unalias_store_reply(error);
        let list = aliases_list_store_reply(error);
        assert_eq!(list, ALIASES_ERROR_REPLY);
        assert!(matches!(
            save,
            ALIAS_CONFLICT_REPLY | ALIAS_STORE_FAILED_REPLY
        ));
        assert!(matches!(
            unalias,
            UNALIAS_INVALID_ARGUMENT_REPLY | UNALIAS_STORE_FAILED_REPLY
        ));
        for reply in [save, unalias, list] {
            assert!(!reply.contains("SECRET"), "{reply}");
            assert!(!reply.contains("/tmp/"), "{reply}");
            assert!(!reply.contains("ses_"), "{reply}");
        }
    }
    assert_eq!(
        alias_save_store_reply(&StoreError::InvalidInput("collision")),
        ALIAS_CONFLICT_REPLY
    );
    assert_eq!(
        alias_save_store_reply(&StoreError::InvalidData("corrupt")),
        ALIAS_STORE_FAILED_REPLY
    );
    assert_eq!(
        unalias_store_reply(&StoreError::InvalidInput("bad")),
        UNALIAS_INVALID_ARGUMENT_REPLY
    );
    assert_eq!(
        unalias_store_reply(&StoreError::InvalidData("corrupt")),
        UNALIAS_STORE_FAILED_REPLY
    );
}

#[tokio::test]
async fn resume_resolves_current_project_alias_precedence_mirror_and_marker() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.opencode.set_sessions(&[
        mock_session("ses_real_1234", "Real Secret Title", Some(PROJECT_DIR)),
        mock_session("ses_alias_wins", "Alias Wins Title", Some(PROJECT_DIR)),
        mock_session("samealias", "Decoy Direct Title", Some(PROJECT_DIR)),
        mock_session("ses_plain", "Plain Title", Some(PROJECT_DIR)),
    ]);
    {
        let store = lock_store(&rig.store);
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_real_1234", "work")
            .expect("alias");
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_alias_wins", "samealias")
            .expect("alias");
    }
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_old");
    assert!(rig.mirror_control.mark_paused(CHAT_ID, "ses_old"));

    rig.handle(1, Some("/resume work")).await;
    let texts = rig.telegram.sent_texts();
    assert_eq!(
        texts,
        vec![
            switch_marker_text(PROJECT_NAME, Some("work"), Some("ses_real_1234")),
            format!("{RESUMED_SESSION_PREFIX}work (ses_real_1234) (Real Secret Title)."),
        ]
    );
    assert_eq!(rig.session().as_deref(), Some("ses_real_1234"));
    assert!(!rig.mirror_control.is_paused(CHAT_ID, "ses_real_1234"));
    assert_eq!(
        rig.mirror_control
            .state_for(CHAT_ID, ChatMode::Bridge, Some("ses_real_1234"))
            .status_line(),
        "Mirror: active"
    );
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/ses_real_1234")
            .len(),
        1
    );
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/active")
            .len(),
        1
    );

    rig.handle(2, Some("/resume work")).await;
    let texts = rig.telegram.sent_texts();
    assert_eq!(texts.len(), 4);
    assert_eq!(
        texts[2],
        switch_marker_text(PROJECT_NAME, Some("work"), Some("ses_real_1234"))
    );
    assert_eq!(
        texts[3],
        format!("{RESUMED_SESSION_PREFIX}work (ses_real_1234) (Real Secret Title).")
    );
    assert_eq!(rig.session().as_deref(), Some("ses_real_1234"));

    rig.handle(3, Some("/resume ses_real_1234")).await;
    let texts = rig.telegram.sent_texts();
    assert_eq!(texts.len(), 6);
    assert_eq!(
        texts[4],
        switch_marker_text(PROJECT_NAME, Some("work"), Some("ses_real_1234"))
    );
    assert_eq!(
        texts[5],
        format!("{RESUMED_SESSION_PREFIX}work (ses_real_1234) (Real Secret Title).")
    );

    rig.handle(4, Some("/resume samealias")).await;
    let texts = rig.telegram.sent_texts();
    assert_eq!(texts.len(), 8);
    assert_eq!(
        texts[6],
        switch_marker_text(PROJECT_NAME, Some("samealias"), Some("ses_alias_wins"))
    );
    assert_eq!(
        texts[7],
        format!("{RESUMED_SESSION_PREFIX}samealias (ses_alias_wins) (Alias Wins Title).")
    );
    assert_eq!(rig.session().as_deref(), Some("ses_alias_wins"));
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/samealias")
            .len(),
        0
    );

    rig.handle(5, Some("/resume ses_plain")).await;
    let texts = rig.telegram.sent_texts();
    assert_eq!(texts.len(), 10);
    assert_eq!(
        texts[8],
        switch_marker_text(PROJECT_NAME, None, Some("ses_plain"))
    );
    assert_eq!(
        texts[9],
        format!("{RESUMED_SESSION_PREFIX}ses_plain (Plain Title).")
    );
    assert_eq!(rig.session().as_deref(), Some("ses_plain"));

    rig.handle(6, Some("/resume notanalias")).await;
    let texts = rig.telegram.sent_texts();
    assert_eq!(texts.len(), 11);
    assert_eq!(texts[10], RESUME_SESSION_NOT_FOUND_REPLY);
    assert_eq!(rig.session().as_deref(), Some("ses_plain"));
    assert_eq!(
        texts
            .iter()
            .filter(|text| text.starts_with(SWITCH_MARKER_PREFIX))
            .count(),
        5
    );
    assert!(rig.opencode.prompt_requests().is_empty());
}

#[tokio::test]
async fn resume_alias_other_project_and_all_failures_emit_no_marker() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    let mut archived = mock_session("ses_archived", "Archived", Some(PROJECT_DIR));
    archived["archived"] = json!(true);
    rig.opencode.set_sessions(&[
        mock_session("ses_current", "Current", Some(PROJECT_DIR)),
        mock_session("ses_second", "Second", Some(SECOND_PROJECT_DIR)),
        mock_session("other", "Decoy Other", Some(PROJECT_DIR)),
        archived,
        mock_session("ses_wrongloc", "Wrong Loc", Some("/tmp/other-project")),
        mock_session("ses_busy", "Busy", Some(PROJECT_DIR)),
        mock_session("ses_activerr", "Active Err", Some(PROJECT_DIR)),
        mock_session("ses_err", "Err", Some(PROJECT_DIR)),
        mock_session("stale", "Decoy Stale", Some(PROJECT_DIR)),
    ]);
    {
        let store = lock_store(&rig.store);
        for (project, session_id, alias) in [
            (SECOND_PROJECT_NAME, "ses_second", "other"),
            (PROJECT_NAME, "ses_archived", "arch"),
            (PROJECT_NAME, "ses_wrongloc", "wrong"),
            (PROJECT_NAME, "ses_missing", "missing"),
            (PROJECT_NAME, "ses_missing", "stale"),
            (PROJECT_NAME, "ses_busy", "busy"),
            (PROJECT_NAME, "ses_activerr", "activerr"),
            (PROJECT_NAME, "ses_err", "err"),
        ] {
            store
                .upsert_alias(CHAT_ID, project, session_id, alias)
                .expect("seed alias");
        }
    }
    rig.set_mode(ChatMode::Bridge);
    rig.bind_session("ses_current");
    assert!(rig.mirror_control.mark_paused(CHAT_ID, "ses_current"));
    rig.opencode.fail_session_get_for("ses_err", 500);

    let mut expected: Vec<String> = Vec::new();
    let mut get_requests_before = rig.opencode.session_get_requests().len();

    rig.handle(1, Some("/resume other")).await;
    expected.push(ALIAS_OTHER_PROJECT_REPLY.to_owned());
    assert_eq!(
        rig.opencode.session_get_requests().len(),
        get_requests_before
    );
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/other")
            .len(),
        0
    );
    assert_eq!(rig.session().as_deref(), Some("ses_current"));

    rig.handle(2, Some("/resume arch")).await;
    expected.push(RESUME_SESSION_ARCHIVED_REPLY.to_owned());
    rig.handle(3, Some("/resume wrong")).await;
    expected.push(RESUME_WRONG_PROJECT_REPLY.to_owned());
    rig.handle(4, Some("/resume missing")).await;
    expected.push(RESUME_SESSION_NOT_FOUND_REPLY.to_owned());

    get_requests_before = rig.opencode.session_get_requests().len();
    rig.handle(5, Some("/resume stale")).await;
    expected.push(RESUME_SESSION_NOT_FOUND_REPLY.to_owned());
    assert_eq!(
        rig.opencode
            .requests_matching("GET", |path| path == "/api/session/stale")
            .len(),
        0
    );
    assert_eq!(
        rig.opencode.session_get_requests().len(),
        get_requests_before + 1
    );

    rig.handle(6, Some("/resume err")).await;
    expected.push(RESUME_SESSION_FAILED_REPLY.to_owned());

    rig.opencode.set_active_error(503);
    rig.handle(7, Some("/resume activerr")).await;
    expected.push(RESUME_ACTIVE_CHECK_FAILED_REPLY.to_owned());
    rig.opencode.allow_active_error();

    rig.opencode.set_active_sessions(&["ses_busy"]);
    rig.handle(8, Some("/resume busy")).await;
    expected.push(RESUME_SESSION_ACTIVE_REPLY.to_owned());
    rig.opencode.set_active_sessions(&[]);

    {
        lock_store(&rig.store)
            .create_run(CHAT_ID, "ses_busy", Some("msg_alias_busy"), MESSAGE_DATE)
            .expect("local active run");
    }
    rig.handle(9, Some("/resume busy")).await;
    expected.push(RESUME_SESSION_ACTIVE_REPLY.to_owned());

    rig.handle(10, Some("/resume ses_archived")).await;
    expected.push(RESUME_SESSION_ARCHIVED_REPLY.to_owned());

    rig.handle(11, Some("/resume ../etc")).await;
    expected.push(RESUME_INVALID_ARGUMENT_REPLY.to_owned());
    rig.handle(12, Some("/resume")).await;
    expected.push(RESUME_USAGE_REPLY.to_owned());

    let current_active = rig.prepare_active_run(CHAT_ID, "ses_current", "msg_current_active");
    let gets_before_blocked = rig.opencode.session_get_requests().len();
    rig.handle(13, Some("/resume busy")).await;
    expected.push(RESUME_BLOCKED_ACTIVE_RUN_REPLY.to_owned());
    assert_eq!(
        rig.opencode.session_get_requests().len(),
        gets_before_blocked
    );
    lock_store(&rig.store)
        .transition_run(current_active.id, RunStatus::Done, MESSAGE_DATE + 1)
        .expect("finish current run");

    assert_eq!(rig.telegram.sent_texts(), expected);
    assert!(
        rig.telegram
            .sent_texts()
            .iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX))
    );
    assert_eq!(rig.session().as_deref(), Some("ses_current"));
    assert!(rig.mirror_control.is_paused(CHAT_ID, "ses_current"));
    for reply in &expected {
        for secret in [
            PROJECT_DIR,
            SECOND_PROJECT_DIR,
            "/tmp/other-project",
            "Decoy",
        ] {
            assert!(!reply.contains(secret), "leaked {secret}: {reply}");
        }
    }
}

#[tokio::test]
async fn resume_alias_without_trusted_project_is_static_without_marker() {
    let rig = DialogueRig::with_projects(BTreeMap::new(), 300).await;
    rig.handle(1, Some("/resume work")).await;
    rig.handle(2, Some("/resume ses_abc")).await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![NO_PROJECTS_REPLY.to_owned(), NO_PROJECTS_REPLY.to_owned()]
    );
    assert!(rig.opencode.requests().is_empty());
    assert_eq!(rig.session(), None);
}

#[tokio::test]
async fn sessions_shows_alias_or_full_id_without_paths_or_other_project_aliases() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    {
        let store = lock_store(&rig.store);
        store
            .set_session(CHAT_ID, "ses_curr_alias_id")
            .expect("bind session");
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_curr_alias_id", "work")
            .expect("alias");
        store
            .upsert_alias(CHAT_ID, SECOND_PROJECT_NAME, "ses_plain_id", "otherproj")
            .expect("other project alias");
    }
    rig.opencode.set_sessions(&[
        mock_session("ses_curr_alias_id", "Current\n  Title", Some(PROJECT_DIR)),
        mock_session("ses_plain_id", "Plain Title", Some(PROJECT_DIR)),
        mock_session(
            "ses_other_proj",
            "Secret Other Title",
            Some("/tmp/other-project"),
        ),
        mock_session("ses_noloc", "No Loc Title", None),
    ]);

    rig.handle(1, Some("/sessions")).await;
    let sent = rig.telegram.sent_texts();
    assert_eq!(sent.len(), 1);
    let reply = &sent[0];
    assert_eq!(
        reply,
        &format!(
            "{SESSIONS_HEADER_PREFIX}{PROJECT_NAME}:\n- work (ses_curr) — Current Title (current)\n- ses_plain_id — Plain Title\n- ses_noloc — No Loc Title"
        )
    );
    for hidden in [
        PROJECT_DIR,
        "/tmp/other-project",
        "Secret Other Title",
        "otherproj",
        "ses_curr_alias_id",
    ] {
        assert!(!reply.contains(hidden), "leaked {hidden}: {reply}");
    }
    assert!(!reply.starts_with(SWITCH_MARKER_PREFIX));
}

#[tokio::test]
async fn status_and_help_show_project_scoped_alias_alongside_safe_id_and_keep_mirror_state() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.opencode.set_sessions(&[mock_session(
        "ses_status_alias_1234",
        "Status Secret Title",
        Some(PROJECT_DIR),
    )]);
    {
        let store = lock_store(&rig.store);
        store
            .set_session(CHAT_ID, "ses_status_alias_1234")
            .expect("bind session");
        store
            .upsert_alias(CHAT_ID, PROJECT_NAME, "ses_status_alias_1234", "work")
            .expect("alias");
    }

    rig.handle(1, Some("/status")).await;
    let status = rig.telegram.sent_texts().last().cloned().expect("status");
    assert_eq!(
        status,
        status_text_for_mode(
            "pult",
            "active",
            "OpenCode: connected (version 2.7.0)",
            PROJECT_NAME,
            "work (ses_status_alias_1234)",
            "none",
            "none",
            0,
            0,
        )
    );
    assert!(!status.contains(PROJECT_DIR));
    assert!(!status.contains("Status Secret Title"));

    rig.handle(2, Some("/help")).await;
    let help = rig.telegram.sent_texts().last().cloned().expect("help");
    assert_eq!(
        help,
        help_text(
            "pult",
            PROJECT_NAME,
            "work (ses_status_alias_1234)",
            "active"
        )
    );

    rig.handle(3, Some("/unalias work")).await;
    rig.handle(4, Some("/status")).await;
    let status = rig.telegram.sent_texts().last().cloned().expect("status");
    assert_eq!(
        status,
        status_text_for_mode(
            "pult",
            "active",
            "OpenCode: connected (version 2.7.0)",
            PROJECT_NAME,
            "ses_status_alias_1234",
            "none",
            "none",
            0,
            0,
        )
    );
    rig.handle(5, Some("/help")).await;
    let help = rig.telegram.sent_texts().last().cloned().expect("help");
    assert_eq!(
        help,
        help_text("pult", PROJECT_NAME, "ses_status_alias_1234", "active")
    );

    {
        lock_store(&rig.store)
            .upsert_alias(
                CHAT_ID,
                SECOND_PROJECT_NAME,
                "ses_status_alias_1234",
                "otherproj",
            )
            .expect("other project alias");
    }
    rig.handle(6, Some("/status")).await;
    let status = rig.telegram.sent_texts().last().cloned().expect("status");
    assert_eq!(
        status,
        status_text_for_mode(
            "pult",
            "active",
            "OpenCode: connected (version 2.7.0)",
            PROJECT_NAME,
            "ses_status_alias_1234",
            "none",
            "none",
            0,
            0,
        )
    );

    {
        lock_store(&rig.store)
            .set_project(CHAT_ID, SECOND_PROJECT_NAME)
            .expect("select project");
    }
    rig.handle(7, Some("/mode bridge")).await;
    let sent = rig.telegram.sent_texts();
    assert_eq!(
        &sent[sent.len() - 2..],
        &[
            switch_marker_text(
                SECOND_PROJECT_NAME,
                Some("otherproj"),
                Some("ses_status_alias_1234")
            ),
            "Mode: bridge.".to_owned(),
        ]
    );
    rig.handle(8, Some("/status")).await;
    let status = rig.telegram.sent_texts().last().cloned().expect("status");
    assert_eq!(
        status,
        status_text_for_mode(
            "bridge",
            "active",
            "OpenCode: connected (version 2.7.0)",
            SECOND_PROJECT_NAME,
            "otherproj (ses_status_alias_1234)",
            "none",
            "none",
            0,
            0,
        )
    );
    rig.handle(9, Some("/help")).await;
    let help = rig.telegram.sent_texts().last().cloned().expect("help");
    assert_eq!(
        help,
        help_text(
            "bridge",
            SECOND_PROJECT_NAME,
            "otherproj (ses_status_alias_1234)",
            "active"
        )
    );
    assert!(!status.contains(PROJECT_DIR));
    assert!(!status.contains(SECOND_PROJECT_DIR));
    assert!(!status.contains("Status Secret Title"));
}

#[tokio::test]
async fn switch_markers_follow_successful_mode_new_project_and_same_session_events_once() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    let mut expected: Vec<String> = Vec::new();

    rig.handle(1, Some("/mode")).await;
    expected.push("Mode: pult.".to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(2, Some("/mode pult")).await;
    expected.push("Mode: pult.".to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(3, Some("/mode bridge")).await;
    expected.push(switch_marker_text(PROJECT_NAME, None, None));
    expected.push("Mode: bridge.".to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(4, Some("/mode bridge")).await;
    expected.push("Mode: bridge.".to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(5, Some("/new")).await;
    let session_one = rig.session().expect("first session");
    expected.push(switch_marker_text(PROJECT_NAME, None, Some(&session_one)));
    expected.push(NEW_SESSION_REPLY.to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(6, Some("/alias work")).await;
    expected.push(format!(
        "{ALIAS_SET_PREFIX}work ({}).",
        short_session_id(&session_one)
    ));
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(7, Some("/mode pult")).await;
    expected.push(switch_marker_text(
        PROJECT_NAME,
        Some("work"),
        Some(&session_one),
    ));
    expected.push("Mode: pult.".to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(8, Some("/mode bridge")).await;
    expected.push(switch_marker_text(
        PROJECT_NAME,
        Some("work"),
        Some(&session_one),
    ));
    expected.push("Mode: bridge.".to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    assert!(rig.mirror_control.mark_paused(CHAT_ID, &session_one));
    rig.handle(9, Some("/project second")).await;
    assert!(!rig.mirror_control.is_paused(CHAT_ID, &session_one));
    expected.push(switch_marker_text(SECOND_PROJECT_NAME, None, None));
    expected.push(format!(
        "{PROJECT_SELECTED_PREFIX}{SECOND_PROJECT_NAME}. The current session was cleared; use /new or send a message to start a session in this project."
    ));
    assert_eq!(rig.telegram.sent_texts(), expected);
    assert_eq!(rig.session(), None);

    rig.handle(10, Some("/project second")).await;
    expected.push(format!(
        "{PROJECT_ALREADY_SELECTED_PREFIX}{SECOND_PROJECT_NAME}."
    ));
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(11, Some("/project nope")).await;
    expected.push(PROJECT_UNKNOWN_REPLY.to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(12, Some("/new")).await;
    let session_two = rig.session().expect("second session");
    expected.push(switch_marker_text(
        SECOND_PROJECT_NAME,
        None,
        Some(&session_two),
    ));
    expected.push(NEW_SESSION_REPLY.to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(13, Some("/new")).await;
    let session_three = rig.session().expect("third session");
    assert_ne!(session_three, session_two);
    expected.push(switch_marker_text(
        SECOND_PROJECT_NAME,
        None,
        Some(&session_three),
    ));
    expected.push(NEW_SESSION_REPLY.to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    rig.handle(14, Some("/mode pult")).await;
    expected.push(switch_marker_text(
        SECOND_PROJECT_NAME,
        None,
        Some(&session_three),
    ));
    expected.push("Mode: pult.".to_owned());
    assert_eq!(rig.telegram.sent_texts(), expected);

    let markers = rig
        .telegram
        .sent_texts()
        .into_iter()
        .filter(|text| text.starts_with(SWITCH_MARKER_PREFIX))
        .count();
    assert_eq!(markers, 8);
}

#[tokio::test]
async fn switch_markers_absent_on_failed_blocked_invalid_and_same_mode_events() {
    let rig = DialogueRig::with_projects(two_projects(), 300).await;
    rig.opencode.set_sessions(&[
        mock_session("ses_active", "Active", Some(PROJECT_DIR)),
        mock_session("ses_other", "Other", Some(PROJECT_DIR)),
    ]);
    let run = rig.prepare_active_run(CHAT_ID, "ses_active", "msg_marker_active");
    let mut expected: Vec<String> = Vec::new();

    rig.handle(1, Some("/project second")).await;
    expected.push(PROJECT_BLOCKED_ACTIVE_RUN_REPLY.to_owned());
    rig.handle(2, Some("/new")).await;
    expected.push(NEW_BLOCKED_ACTIVE_RUN_REPLY.to_owned());
    rig.handle(3, Some("/resume ses_other")).await;
    expected.push(RESUME_BLOCKED_ACTIVE_RUN_REPLY.to_owned());

    lock_store(&rig.store)
        .transition_run(run.id, RunStatus::Done, MESSAGE_DATE + 1)
        .expect("finish active run");

    rig.handle(4, Some("/resume missing")).await;
    expected.push(RESUME_SESSION_NOT_FOUND_REPLY.to_owned());
    rig.handle(5, Some("/resume")).await;
    expected.push(RESUME_USAGE_REPLY.to_owned());
    rig.handle(6, Some("/resume ../etc")).await;
    expected.push(RESUME_INVALID_ARGUMENT_REPLY.to_owned());
    rig.handle(7, Some("/project nope")).await;
    expected.push(PROJECT_UNKNOWN_REPLY.to_owned());
    rig.handle(8, Some("/project ghostlink")).await;
    expected.push(format!("{PROJECT_ALREADY_SELECTED_PREFIX}{PROJECT_NAME}."));

    rig.opencode.fail_session_create(500);
    rig.handle(9, Some("/new")).await;
    expected.push(NEW_SESSION_FAILED_REPLY.to_owned());
    rig.opencode.allow_session_create();

    rig.handle(10, Some("/mode BAD")).await;
    expected.push(MODE_INVALID_ARGUMENT_REPLY.to_owned());
    rig.handle(11, Some("/mode")).await;
    expected.push("Mode: pult.".to_owned());
    rig.handle(12, Some("/mode pult")).await;
    expected.push("Mode: pult.".to_owned());

    assert_eq!(rig.telegram.sent_texts(), expected);
    assert!(
        rig.telegram
            .sent_texts()
            .iter()
            .all(|text| !text.starts_with(SWITCH_MARKER_PREFIX))
    );
    assert_eq!(rig.session().as_deref(), Some("ses_active"));
    assert_eq!(
        lock_store(&rig.store).get_mode(CHAT_ID).expect("mode"),
        ChatMode::Pult
    );
    assert!(
        lock_store(&rig.store)
            .list_aliases(CHAT_ID)
            .expect("aliases")
            .is_empty()
    );
}

#[tokio::test]
async fn auto_created_pult_session_emits_one_marker_before_prompt_without_db_or_prompt_leak() {
    let rig = DialogueRig::new().await;
    rig.handle(1, Some("hello automatic")).await;
    let session = rig.session().expect("session");
    let expected_marker = switch_marker_text(PROJECT_NAME, None, Some(&session));
    assert_eq!(rig.telegram.sent_texts(), vec![expected_marker.clone()]);
    assert_eq!(
        rig.telegram
            .sent_texts()
            .iter()
            .filter(|text| text.starts_with(SWITCH_MARKER_PREFIX))
            .count(),
        1
    );

    let prompts = rig.opencode.prompt_requests();
    assert_eq!(prompts.len(), 1);
    let prompt_text = format!("hello automatic\n{TELEGRAM_ORIGIN_MARKER}");
    assert_eq!(prompts[0].json()["text"], json!(prompt_text));
    assert_eq!(prompt_text.matches(TELEGRAM_ORIGIN_MARKER).count(), 1);
    assert!(!prompt_text.contains("переключено"));
    assert!(!prompt_text.contains(SWITCH_MARKER_PREFIX));
    assert!(!prompt_text.contains(&session));

    let store = lock_store(&rig.store);
    let inbox = store.list_all().expect("inbox");
    assert!(inbox.is_empty());
    assert!(!format!("{inbox:?}").contains(expected_marker.as_str()));
    let outbox = store.list_outbox().expect("outbox");
    assert_eq!(outbox.len(), 1);
    assert!(outbox[0].payload.is_none());
    assert!(outbox[0].kind == ghost_link_store::OutboxKind::Text);
    assert!(outbox[0].purpose == ghost_link_store::OutboxPurpose::Notification);
    assert!(
        store
            .list_queued_prompts(&session)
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

#[tokio::test]
async fn switch_marker_logs_are_static_and_never_include_marker_project_alias_or_session() {
    let capture = LogCapture::start();
    let projects = BTreeMap::from([("secretproject".to_owned(), PathBuf::from(PROJECT_DIR))]);
    let rig = DialogueRig::with_projects(projects, 300).await;
    rig.opencode.put_session(mock_session(
        "ses_secretlabel1234",
        "Secret Title",
        Some(PROJECT_DIR),
    ));
    rig.bind_session("ses_secretlabel1234");

    rig.handle(1, Some("/alias secretalias")).await;
    rig.handle(2, Some("/mode bridge")).await;
    rig.handle(3, Some("/resume ses_secretlabel1234")).await;
    rig.handle(4, Some("/unalias secretalias")).await;
    rig.handle(5, Some("/mode pult")).await;

    let sent = rig.telegram.sent_texts();
    assert!(
        sent.iter()
            .any(|text| text == "─── переключено на secretproject / secretalias ───"),
        "{sent:?}"
    );
    let logs = capture.contents();
    for secret in [
        "───",
        "переключено",
        "secretproject",
        "secretalias",
        "ses_secretlabel1234",
        "ses_secre",
        PROJECT_DIR,
        "Secret Title",
    ] {
        assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
    }
    assert!(logs.contains("switch marker enqueued"), "{logs}");
}
