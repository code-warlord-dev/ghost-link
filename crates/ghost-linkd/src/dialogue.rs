//! OpenCode-aware Telegram dialogue handling and run reconciliation.
//!
//! [`Dialogue`] translates admitted Telegram updates into OpenCode session
//! creation and prompt calls, enforces one active run per session, offers
//! one-time TTL-bounded Queue / Interrupt-and-send callbacks for busy
//! sessions, dispatches locally queued follow-up prompts after a run reaches
//! a terminal state, and finalizes runs from OpenCode SSE events or
//! reconciliation. It never logs message text, prompts, callback keys, or
//! credentials: logs carry identifiers, statuses, and counts only.
//!
//! Shared state is an `Arc<Mutex<Store>>`; the mutex is never held across an
//! `.await`, so the Telegram polling loop and the OpenCode event loop can run
//! concurrently on the same runtime without blocking each other.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghost_link_core::{
    AcceptedCallback, AcceptedUpdate, CallbackAction, Command, PermissionDecisionChoice, RunStatus,
};
use ghost_link_opencode::{
    CreateSessionRequest, Delivery, OpencodeClient, PermissionDecision, PermissionRequest,
    PromptRequest, ServerEvent, SessionLocation, SessionMessage, assistant_text,
    decode_permission_asked, decode_permission_replied,
};
use ghost_link_store::{
    NewPendingAction, NewQueuedPrompt, PENDING_ACTION_KIND_BUSY_CHOICE,
    PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM, PENDING_ACTION_KIND_PERMISSION_CHOICE,
    PendingAction, PendingPermission, QueuedPrompt, RunRecord, Store, StoreError,
    TakePendingAction,
};
use ghost_link_tg::{InlineButton, TelegramClient, TelegramError};
use serde_json::Value;
use thiserror::Error;
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::format::{
    DOCUMENT_THRESHOLD_UTF16_UNITS, TELEGRAM_SAFE_MESSAGE_UTF16_UNITS, escape_html_text,
    markdown_to_telegram_html, split_for_telegram, utf16_len,
};

/// Maximum number of characters Telegram accepts in one text message.
pub const TELEGRAM_MAX_MESSAGE_CHARS: usize = 4096;
/// Queue priority for ordinary Queue callbacks and FIFO ordering.
pub const QUEUE_PRIORITY: i64 = 0;
/// Queue priority for Interrupt-and-send callbacks (dispatched before normal queue entries).
pub const INTERRUPT_AND_SEND_PRIORITY: i64 = 1;
/// Label of the Queue inline button.
pub const QUEUE_BUTTON_TEXT: &str = "Queue";
/// Label of the Interrupt-and-send inline button.
pub const INTERRUPT_BUTTON_TEXT: &str = "Interrupt and send";
/// Filename used when a long assistant answer is delivered as a document.
pub const RESPONSE_DOCUMENT_FILENAME: &str = "ghostlink-response.md";
/// Caption attached to a long assistant answer delivered as a document.
pub const RESPONSE_DOCUMENT_CAPTION: &str =
    "Response is too long for a message; attached as a file.";
/// Telegram parse mode used for formatted assistant answer chunks and permission UI.
pub const FORMATTED_PARSE_MODE: &str = "HTML";
/// Safe HTML message budget in UTF-16 code units for permission descriptions.
pub const PERMISSION_SAFE_MESSAGE_UTF16_UNITS: usize = 3500;
/// Label of the Once permission button.
pub const PERMISSION_ONCE_BUTTON_TEXT: &str = "Once";
/// Label of the Always permission button.
pub const PERMISSION_ALWAYS_BUTTON_TEXT: &str = "Always";
/// Label of the Deny permission button.
pub const PERMISSION_DENY_BUTTON_TEXT: &str = "Deny";
/// Label of the Confirm always button on the Always-rule preview.
pub const PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT: &str = "Confirm always";
/// Label of the Deny button on the Always-rule preview.
pub const PERMISSION_CONFIRM_DENY_BUTTON_TEXT: &str = "Deny";
/// Filename prefix for long permission request documents.
pub const PERMISSION_REQUEST_DOCUMENT_PREFIX: &str = "permission-request-";
/// Filename prefix for long Always-rule documents.
pub const PERMISSION_RULE_DOCUMENT_PREFIX: &str = "permission-rule-";
/// Caption for a long permission request document.
pub const PERMISSION_REQUEST_DOCUMENT_CAPTION: &str =
    "The full permission request is attached. Choose Once, Always, or Deny below.";
/// Caption for a long Always-rule document.
pub const PERMISSION_RULE_DOCUMENT_CAPTION: &str =
    "The full Always rule is attached. Confirm or deny below.";
/// Short button-message text after a long permission request document.
pub const PERMISSION_REQUEST_DOCUMENT_PROMPT: &str =
    "The full permission request is attached above. Choose an action:";
/// Short button-message text after a long Always-rule document.
pub const PERMISSION_RULE_DOCUMENT_PROMPT: &str =
    "The full Always rule is attached above. Confirm or deny:";
/// Callback answer when a permission request is allowed once.
pub const CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY: &str = "Allowed once.";
/// Callback answer when the Always-rule preview is opened.
pub const CALLBACK_PERMISSION_ALWAYS_CONFIRM_REPLY: &str =
    "Confirm whether to save this Always rule.";
/// Callback answer when the Always rule is saved.
pub const CALLBACK_PERMISSION_ALWAYS_ALLOWED_REPLY: &str = "Always rule allowed and saved.";
/// Callback answer when a permission request is denied.
pub const CALLBACK_PERMISSION_DENIED_REPLY: &str = "Denied.";
/// Callback answer when a permission decision could not be delivered to OpenCode.
pub const CALLBACK_PERMISSION_FAILED_REPLY: &str =
    "Could not deliver the permission decision to OpenCode.";
/// Callback answer when a long Always rule could not be delivered and was denied.
pub const CALLBACK_PERMISSION_DOCUMENT_FAILED_REPLY: &str =
    "Could not show the full Always rule; the permission request was denied.";
/// Chat notice when a permission request expires and is denied.
pub const PERMISSION_EXPIRED_NOTICE: &str = "Permission request expired and was denied.";
/// Chat notice when a full permission request document could not be delivered.
pub const PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE: &str =
    "Could not deliver the full permission request; it was denied for safety.";
/// Chat notice when a permission button message could not be delivered.
pub const PERMISSION_REQUEST_DELIVERY_FAILED_DENIED_NOTICE: &str =
    "Could not show the permission buttons; the permission request was denied for safety.";
/// Chat notice when a full Always-rule document could not be delivered.
pub const PERMISSION_RULE_DOCUMENT_FAILED_DENIED_NOTICE: &str =
    "Could not deliver the full Always rule; the permission request was denied for safety.";
/// Chat notice when an Always confirmation button message could not be delivered.
pub const PERMISSION_RULE_DELIVERY_FAILED_DENIED_NOTICE: &str =
    "Could not show the Always confirmation; the permission request was denied for safety.";

/// Static greeting for `/start`.
pub const START_REPLY: &str = "GhostLink is running. Use /help to see available commands.";
/// Static help text for `/help`.
pub const HELP_REPLY: &str = "/start — show greeting\n/help — show this help\n/new — start a new OpenCode session\n/status — show GhostLink status\n/cancel — interrupt the active run (/stop alias)\nSend any text to prompt the current session.";
/// Confirmation after `/new` creates and stores a session.
pub const NEW_SESSION_REPLY: &str = "New OpenCode session created.";
/// Reply when `/new` is requested while the current session has an active run.
pub const NEW_BLOCKED_ACTIVE_RUN_REPLY: &str =
    "A run is active for the current session. Wait for it to finish before starting a new session.";
/// Reply when session creation fails because OpenCode is unavailable or rejects it.
pub const NEW_SESSION_FAILED_REPLY: &str =
    "OpenCode is unavailable right now; the session was not created. Please try again later.";
/// Reply when a session must be created before sending a prompt and creation fails.
pub const PROMPT_SESSION_FAILED_REPLY: &str =
    "OpenCode is unavailable right now; the prompt was not sent. Please try again later.";
/// Reply when the prompt API call fails. The prompt is never retried automatically.
pub const PROMPT_FAILED_REPLY: &str = "Could not send the prompt to OpenCode. It was not retried automatically; send a new message to try again.";
/// Prompt-plus-buttons text sent when a prompt arrives during an active run.
pub const BUSY_SESSION_REPLY: &str = "A run is already active. How should I handle your message?";
/// Callback answer when a prompt was queued behind the active run.
pub const CALLBACK_QUEUED_REPLY: &str = "Queued.";
/// Callback answer when a callback key is unknown, used, expired, or not bound to this user/chat.
pub const CALLBACK_UNAVAILABLE_REPLY: &str = "This action is no longer available.";
/// Callback answer when an interrupt request was accepted for the active run.
pub const CALLBACK_INTERRUPTING_REPLY: &str =
    "Interrupting the current run; your message will be sent next.";
/// Callback answer when the interrupt request failed but the prompt was queued.
pub const CALLBACK_INTERRUPT_FAILED_REPLY: &str =
    "Could not interrupt the current run; your message is queued.";
/// Callback answer when Interrupt-and-send finds no active run and starts the prompt immediately.
pub const CALLBACK_INTERRUPT_IDLE_REPLY: &str =
    "The run already finished; sending your message now.";
/// Reply when `/cancel` or `/stop` finds no active run.
pub const CANCEL_NO_ACTIVE_REPLY: &str = "There is no active run to cancel.";
/// Reply when `/cancel` or `/stop` successfully requested an interrupt and cleared the queue.
pub const CANCEL_REQUESTED_REPLY: &str =
    "Cancellation requested. Queued messages for this session were cleared.";
/// Reply when `/cancel` or `/stop` could not request an interrupt.
pub const CANCEL_FAILED_REPLY: &str =
    "Could not interrupt the active run. It is still running; please try again.";
/// Reply when an admitted message has no usable text payload.
pub const ONLY_TEXT_SUPPORTED_REPLY: &str = "Only text prompts are supported.";
/// Notice sent when a run fails.
pub const RUN_FAILED_NOTICE: &str = "The OpenCode run failed.";
/// Notice sent when a run is interrupted or aborted.
pub const RUN_ABORTED_NOTICE: &str = "The OpenCode run was interrupted.";
/// Notice sent when OpenCode reports success but returns no assistant text.
pub const RUN_NO_ANSWER_NOTICE: &str = "The run finished without a text answer.";
/// Notice sent when reconciliation finds a run that is no longer active without a
/// final answer (for example after an OpenCode crash or restart).
pub const RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE: &str =
    "The run ended without a final answer. It was not retried automatically.";

/// Error from dialogue handling that must propagate to the polling loop.
#[derive(Debug, Error)]
pub enum RuntimeError {
    /// SQLite persistence failure.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Telegram transport or API failure.
    #[error(transparent)]
    Telegram(#[from] TelegramError),
}

/// Outcome inferred from a session's newest turn messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunOutcome {
    /// Execution succeeded; carries the final assistant text when present.
    Succeeded(Option<String>),
    /// Execution failed.
    Failed,
    /// Execution was interrupted or aborted.
    Aborted,
    /// The backend is no longer active but no terminal outcome was recorded
    /// (for example a partial assistant message left by a crash).
    Incomplete,
}

/// Enum describing the result of an attempted queued-prompt start.
enum QueuedStart {
    /// A queued prompt was atomically claimed and its run created.
    Started(RunRecord, QueuedPrompt),
    /// No action is needed (active run exists, queue is empty, or another
    /// starter/cancellation is already in progress).
    Skipped,
}

/// Shared dialogue state used by the Telegram poller and event loop.
pub struct Dialogue {
    telegram: Arc<TelegramClient>,
    opencode: Arc<OpencodeClient>,
    store: Arc<Mutex<Store>>,
    default_project: PathBuf,
    confirmation_ttl_secs: i64,
    in_flight_prompts: Mutex<HashSet<String>>,
    queue_start_lock: Mutex<()>,
    canceling_sessions: Mutex<HashSet<String>>,
    finalizing_runs: Mutex<HashSet<i64>>,
    expiry_tasks: Mutex<HashMap<String, AbortHandle>>,
}

impl Dialogue {
    /// Creates dialogue state around the shared adapters and store.
    ///
    /// `default_project` is the trusted project directory used for `/new`
    /// until project selection commands exist. `confirmation_ttl_secs` is the
    /// lifetime of busy-session pending actions (and later confirmations).
    pub fn new(
        telegram: Arc<TelegramClient>,
        opencode: Arc<OpencodeClient>,
        store: Arc<Mutex<Store>>,
        default_project: PathBuf,
        confirmation_ttl_secs: u64,
    ) -> Self {
        Self {
            telegram,
            opencode,
            store,
            default_project,
            confirmation_ttl_secs: i64::try_from(confirmation_ttl_secs).unwrap_or(i64::MAX),
            in_flight_prompts: Mutex::new(HashSet::new()),
            queue_start_lock: Mutex::new(()),
            canceling_sessions: Mutex::new(HashSet::new()),
            finalizing_runs: Mutex::new(HashSet::new()),
            expiry_tasks: Mutex::new(HashMap::new()),
        }
    }

    pub(crate) fn opencode(&self) -> &Arc<OpencodeClient> {
        &self.opencode
    }

    pub(crate) fn store(&self) -> &Arc<Mutex<Store>> {
        &self.store
    }

    /// Handles one admitted Telegram update, sending any immediate reply.
    ///
    /// Commands and plain text are processed in order on the poller task. A
    /// successful prompt call produces no immediate reply; the final answer is
    /// delivered by the SSE/reconciliation path.
    pub async fn handle_update(&self, accepted: &AcceptedUpdate) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        match accepted.command() {
            Some(Command::Start) => self.reply(chat_id, START_REPLY).await,
            Some(Command::Help) => self.reply(chat_id, HELP_REPLY).await,
            Some(Command::New) => self.handle_new(chat_id).await,
            Some(Command::Status) => self.handle_status(chat_id).await,
            Some(Command::Cancel) => self.handle_cancel(chat_id).await,
            None => self.handle_plain_text(accepted).await,
        }
    }

    /// Sends a plain static reply or notice to Telegram, splitting long text
    /// into chunks of at most [`TELEGRAM_MAX_MESSAGE_CHARS`] characters.
    ///
    /// Agent final answers use [`Dialogue::send_assistant_answer`] instead so
    /// they get Markdown formatting, code-fence-safe splitting, and document
    /// delivery for very long output.
    pub async fn send_text(&self, chat_id: i64, text: &str) -> Result<(), TelegramError> {
        for chunk in split_message(text, TELEGRAM_MAX_MESSAGE_CHARS) {
            self.telegram.send_message(chat_id, &chunk).await?;
        }
        Ok(())
    }

    /// Delivers an agent final answer with safe HTML formatting and fallbacks.
    ///
    /// Answers longer than [`DOCUMENT_THRESHOLD_UTF16_UNITS`] UTF-16 code units
    /// are sent as a Markdown document with a short caption; if the upload
    /// fails, delivery falls back to chunked text. Other answers are split on
    /// Markdown source with [`split_for_telegram`], converted chunk by chunk to
    /// Telegram HTML, and sent with `parse_mode=HTML`. If Telegram rejects a
    /// formatted chunk as unparsable HTML/entities, that chunk and all
    /// remaining chunks are sent once as plain text without retrying HTML.
    pub async fn send_assistant_answer(
        &self,
        chat_id: i64,
        text: &str,
    ) -> Result<(), TelegramError> {
        if text.is_empty() {
            return Ok(());
        }
        if utf16_len(text) > DOCUMENT_THRESHOLD_UTF16_UNITS {
            match self
                .telegram
                .send_document(
                    chat_id,
                    RESPONSE_DOCUMENT_FILENAME,
                    text.as_bytes(),
                    Some(RESPONSE_DOCUMENT_CAPTION),
                    None,
                )
                .await
            {
                Ok(()) => return Ok(()),
                Err(error) => {
                    tracing::warn!(
                        chat_id,
                        error = %error,
                        "document delivery failed; falling back to chunked text"
                    );
                }
            }
        }

        let chunks = split_for_telegram(text, TELEGRAM_SAFE_MESSAGE_UTF16_UNITS);
        let mut plain_mode = false;
        for chunk in chunks {
            if plain_mode {
                self.telegram.send_message(chat_id, &chunk).await?;
                continue;
            }
            let html = markdown_to_telegram_html(&chunk);
            if html.is_empty() {
                self.telegram.send_message(chat_id, &chunk).await?;
                continue;
            }
            match self
                .telegram
                .send_formatted_message(chat_id, &html, FORMATTED_PARSE_MODE)
                .await
            {
                Ok(()) => {}
                Err(error) => {
                    if is_html_parse_rejection(&error) {
                        tracing::warn!(
                            chat_id,
                            error_code = 400,
                            "formatted Telegram message rejected; falling back to plain text"
                        );
                        plain_mode = true;
                        self.telegram.send_message(chat_id, &chunk).await?;
                    } else {
                        return Err(error);
                    }
                }
            }
        }
        Ok(())
    }

    async fn reply(&self, chat_id: i64, text: &str) -> Result<(), RuntimeError> {
        self.send_text(chat_id, text).await?;
        Ok(())
    }

    async fn handle_new(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let active = {
            let store = lock_store(&self.store);
            match store.get_session(chat_id)? {
                Some(session) => store.active_run(&session)?.is_some(),
                None => false,
            }
        };
        if active {
            return self.reply(chat_id, NEW_BLOCKED_ACTIVE_RUN_REPLY).await;
        }
        match self.ensure_new_session(chat_id).await? {
            Some(_) => self.reply(chat_id, NEW_SESSION_REPLY).await,
            None => self.reply(chat_id, NEW_SESSION_FAILED_REPLY).await,
        }
    }

    /// Creates a new OpenCode session with a client-generated ID and stores
    /// the chat mapping. Returns `Ok(None)` when OpenCode fails or returns an
    /// unusable ID; the failure is logged without secrets.
    async fn ensure_new_session(&self, chat_id: i64) -> Result<Option<String>, StoreError> {
        let session_id = format!("ses_{}", Uuid::new_v4().simple());
        let request = CreateSessionRequest {
            id: Some(session_id),
            location: SessionLocation {
                directory: self.default_project.clone(),
            },
            title: Some("GhostLink".to_owned()),
        };
        let created = match self.opencode.create_session(&request).await {
            Ok(session) => session,
            Err(error) => {
                tracing::warn!(chat_id, error = %error, "OpenCode session creation failed");
                return Ok(None);
            }
        };
        if created.id.trim().is_empty() {
            tracing::warn!(chat_id, "OpenCode returned a session with an empty id");
            return Ok(None);
        }
        match lock_store(&self.store).set_session(chat_id, &created.id) {
            Ok(()) => Ok(Some(created.id)),
            Err(StoreError::InvalidInput(_)) => {
                tracing::warn!(chat_id, "OpenCode returned an invalid session id");
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }

    async fn handle_status(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let health = self.opencode.health().await;
        let active_status = {
            let store = lock_store(&self.store);
            match store.get_session(chat_id)? {
                Some(session) => store.active_run(&session)?.map(|run| run.status),
                None => None,
            }
        };
        let backend_line = match health {
            Ok(info) => format!("OpenCode: connected (version {})", info.version),
            Err(error) => {
                tracing::debug!(chat_id, error = %error, "OpenCode health check failed");
                "OpenCode: unavailable".to_owned()
            }
        };
        let run_line = match active_status {
            Some(status) => format!("Active run: {}", status_label(status)),
            None => "Active run: none".to_owned(),
        };
        let text = format!("GhostLink is running.\n{backend_line}\n{run_line}");
        self.reply(chat_id, &text).await
    }

    async fn handle_plain_text(&self, accepted: &AcceptedUpdate) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        let Some(text) = accepted.text().filter(|text| !text.trim().is_empty()) else {
            return self.reply(chat_id, ONLY_TEXT_SUPPORTED_REPLY).await;
        };

        let existing_session = { lock_store(&self.store).get_session(chat_id)? };
        let session = match existing_session {
            Some(session) => session,
            None => match self.ensure_new_session(chat_id).await? {
                Some(session) => session,
                None => return self.reply(chat_id, PROMPT_SESSION_FAILED_REPLY).await,
            },
        };

        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        let created_run = {
            let _start_guard = lock_queue_start(&self.queue_start_lock);
            let store = lock_store(&self.store);
            if store.active_run(&session)?.is_some() {
                None
            } else {
                self.mark_in_flight(&session);
                let created = store.create_run(chat_id, &session, Some(&prompt_id), unix_now());
                match created {
                    Ok(run) => Some(run),
                    Err(StoreError::ActiveRunExists { .. }) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        None
                    }
                    Err(error) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        return Err(error.into());
                    }
                }
            }
        };
        let Some(run) = created_run else {
            return self
                .handle_busy_prompt(chat_id, accepted.from_id(), &session, text)
                .await;
        };

        let request = PromptRequest {
            id: Some(prompt_id),
            text: text.to_owned(),
            delivery: Delivery::Queue,
            resume: Some(true),
        };
        let result = self.opencode.prompt(&session, &request).await;

        match result {
            Ok(_) => {
                self.clear_in_flight(&session);
                tracing::info!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    "prompt accepted by OpenCode"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    error = %error,
                    "OpenCode prompt failed; run will not be retried automatically"
                );
                let transition = self.transition_run(run.id, RunStatus::Failed);
                self.clear_in_flight(&session);
                transition?;
                self.reply(chat_id, PROMPT_FAILED_REPLY).await
            }
        }
    }

    async fn handle_busy_prompt(
        &self,
        chat_id: i64,
        from_id: u64,
        session_id: &str,
        text: &str,
    ) -> Result<(), RuntimeError> {
        let now = unix_now();
        let key = Uuid::new_v4().simple().to_string();
        let queue_data = CallbackAction::Queue
            .callback_data(&key)
            .map_err(|_| StoreError::InvalidData("invalid generated callback key"))?;
        let interrupt_data = CallbackAction::InterruptAndSend
            .callback_data(&key)
            .map_err(|_| StoreError::InvalidData("invalid generated callback key"))?;
        let pending = NewPendingAction {
            key: key.clone(),
            kind: PENDING_ACTION_KIND_BUSY_CHOICE.to_owned(),
            chat_id,
            from_id,
            session_id: Some(session_id.to_owned()),
            prompt_text: text.to_owned(),
            message_id: None,
            permission: None,
            created_at: now,
            expires_at: now.saturating_add(self.confirmation_ttl_secs),
        };
        let created = lock_store(&self.store).create_pending_action(&pending)?;

        let buttons = vec![
            vec![InlineButton::new(QUEUE_BUTTON_TEXT, queue_data)],
            vec![InlineButton::new(INTERRUPT_BUTTON_TEXT, interrupt_data)],
        ];
        match self
            .telegram
            .send_message_with_keyboard(chat_id, BUSY_SESSION_REPLY, &buttons)
            .await
        {
            Ok(message_id) => {
                if let Err(error) =
                    lock_store(&self.store).set_pending_action_message_id(&created.key, message_id)
                {
                    tracing::warn!(
                        chat_id,
                        session_id,
                        error = %error,
                        "failed to persist busy choice message id"
                    );
                }
                tracing::info!(
                    chat_id,
                    session_id,
                    "busy prompt saved; queue/interrupt buttons sent"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id,
                    error = %error,
                    "failed to send busy choice buttons; pending action left to expire"
                );
                Err(error.into())
            }
        }
    }

    /// Handles one admitted callback query whose pending action is validated
    /// by the caller's ingress admission.
    ///
    /// The pending action is atomically consumed at most once and must match
    /// the callback's user and chat and the action prefix's expected kind.
    /// Unknown, already-used, wrong-user, wrong-kind, and expired keys never
    /// execute an action; they receive a generic unavailable callback answer
    /// (best effort). Callback answer failures are logged and never fail the
    /// polling loop.
    pub async fn handle_callback(
        self: &Arc<Self>,
        accepted: impl std::borrow::Borrow<AcceptedCallback>,
    ) -> Result<(), RuntimeError> {
        let accepted = accepted.borrow();
        let now = unix_now();
        let Some(expected_kind) = expected_kind_for_callback(accepted.action()) else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "callback action has no pending action kind"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let taken = {
            let store = lock_store(&self.store);
            store.take_pending_action_for_kind(
                accepted.key(),
                accepted.from_id(),
                accepted.chat_id(),
                now,
                expected_kind,
            )?
        };
        match taken {
            TakePendingAction::NotFoundOrUnauthorized => {
                tracing::debug!(
                    chat_id = accepted.chat_id(),
                    "callback action unavailable (missing, used, or unauthorized)"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            TakePendingAction::Expired => {
                tracing::info!(chat_id = accepted.chat_id(), "callback action expired");
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            TakePendingAction::Taken(action) => {
                self.handle_taken_callback(accepted, *action, now).await
            }
        }
    }

    async fn handle_taken_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        match action.kind.as_str() {
            PENDING_ACTION_KIND_BUSY_CHOICE => {
                self.handle_busy_choice_callback(accepted, action, now)
                    .await
            }
            PENDING_ACTION_KIND_PERMISSION_CHOICE => {
                self.abort_expiry_task(&action.key);
                self.handle_permission_choice_callback(accepted, action, now)
                    .await
            }
            PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM => {
                self.abort_expiry_task(&action.key);
                self.handle_permission_always_confirm_callback(accepted, action, now)
                    .await
            }
            _ => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    kind = %action.kind,
                    "unsupported pending action kind consumed by callback; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_busy_choice_callback(
        &self,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
        else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "busy pending action has no session; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let session_id = session_id.to_owned();
        let chat_id = action.chat_id;
        let message_id = action.message_id;
        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        match accepted.action() {
            CallbackAction::Queue => {
                self.enqueue_queued_prompt(
                    chat_id,
                    &session_id,
                    action.prompt_text,
                    prompt_id,
                    QUEUE_PRIORITY,
                    now,
                )?;
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    priority = QUEUE_PRIORITY,
                    "prompt queued from busy callback"
                );
                self.clear_keyboard_best_effort(chat_id, message_id).await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_QUEUED_REPLY,
                )
                .await;
                self.start_next_queued_if_idle(&session_id).await
            }
            CallbackAction::InterruptAndSend => {
                let active = { lock_store(&self.store).active_run(&session_id)?.is_some() };
                let reply = if active {
                    match self.opencode.interrupt(&session_id, false).await {
                        Ok(_) => {
                            tracing::info!(
                                chat_id,
                                session_id = %session_id,
                                "OpenCode interrupt requested from busy callback"
                            );
                            CALLBACK_INTERRUPTING_REPLY
                        }
                        Err(error) => {
                            tracing::warn!(
                                chat_id,
                                session_id = %session_id,
                                error = %error,
                                "OpenCode interrupt failed from busy callback; prompt stays queued"
                            );
                            CALLBACK_INTERRUPT_FAILED_REPLY
                        }
                    }
                } else {
                    CALLBACK_INTERRUPT_IDLE_REPLY
                };
                self.enqueue_queued_prompt(
                    chat_id,
                    &session_id,
                    action.prompt_text,
                    prompt_id,
                    INTERRUPT_AND_SEND_PRIORITY,
                    now,
                )?;
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    priority = INTERRUPT_AND_SEND_PRIORITY,
                    "interrupt-and-send prompt queued from busy callback"
                );
                self.clear_keyboard_best_effort(chat_id, message_id).await;
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                self.start_next_queued_if_idle(&session_id).await
            }
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-busy callback action matched busy pending action; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_permission_choice_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let Some(permission) = action.permission.clone() else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "permission pending action has no permission context; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
            .map(str::to_owned)
        else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "permission pending action has no session; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let own_message_id = action.message_id.or(accepted.message_id());
        match accepted.action() {
            CallbackAction::PermissionOnce => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission once callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            CallbackAction::PermissionDeny => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission deny callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let siblings = self
                    .invalidate_session_permission_actions(&session_id, now)
                    .await;
                self.clear_keyboards_for_actions(&siblings).await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_DENIED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            CallbackAction::PermissionAlways => {
                self.handle_permission_always_preview(
                    accepted,
                    action.chat_id,
                    action.from_id,
                    permission,
                    session_id,
                    own_message_id,
                    now,
                )
                .await
            }
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-choice callback action matched permission action; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_permission_always_preview(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        chat_id: i64,
        from_id: u64,
        permission: PendingPermission,
        session_id: String,
        own_message_id: Option<i64>,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let rendered = render_permission_rule_message(&permission);
        let long = permission_message_too_long(&rendered);
        let confirm_key = Uuid::new_v4().simple().to_string();
        if long {
            let filename = format!(
                "{PERMISSION_RULE_DOCUMENT_PREFIX}{}.txt",
                &confirm_key[..12]
            );
            if let Err(error) = self
                .telegram
                .send_document(
                    chat_id,
                    &filename,
                    rendered.plain.as_bytes(),
                    Some(PERMISSION_RULE_DOCUMENT_CAPTION),
                    None,
                )
                .await
            {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "failed to deliver Always rule document; denying permission"
                );
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.deny_permission_and_clear_session(
                    &session_id,
                    &permission.request_id,
                    chat_id,
                    PERMISSION_RULE_DOCUMENT_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_DOCUMENT_FAILED_REPLY,
                )
                .await;
                return Ok(());
            }
        }

        let pending = NewPendingAction {
            key: confirm_key.clone(),
            kind: PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM.to_owned(),
            chat_id,
            from_id,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: None,
            permission: Some(permission.clone()),
            created_at: now,
            expires_at: now.saturating_add(self.confirmation_ttl_secs),
        };
        let created = { lock_store(&self.store).create_pending_action(&pending) };
        match created {
            Ok(_) => {}
            Err(StoreError::PendingActionExists) => {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    "Always confirmation already exists; ignoring duplicate"
                );
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                return Ok(());
            }
            Err(error) => {
                tracing::error!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "failed to persist Always confirmation; denying permission"
                );
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.deny_permission_and_clear_session(
                    &session_id,
                    &permission.request_id,
                    chat_id,
                    PERMISSION_RULE_DELIVERY_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_FAILED_REPLY,
                )
                .await;
                return Ok(());
            }
        }
        self.schedule_permission_expiry(&confirm_key, pending.expires_at);

        let confirm_data =
            permission_callback_data(CallbackAction::PermissionAlwaysConfirm, &confirm_key)?;
        let deny_data =
            permission_callback_data(CallbackAction::PermissionAlwaysDeny, &confirm_key)?;
        let buttons = vec![vec![
            InlineButton::new(PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT, confirm_data),
            InlineButton::new(PERMISSION_CONFIRM_DENY_BUTTON_TEXT, deny_data),
        ]];
        let send_result = if long {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    PERMISSION_RULE_DOCUMENT_PROMPT,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        } else {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    &rendered.html,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        };
        match send_result {
            Ok(message_id) => {
                if let Err(error) =
                    lock_store(&self.store).set_pending_action_message_id(&confirm_key, message_id)
                {
                    tracing::warn!(
                        chat_id,
                        session_id = %session_id,
                        error = %error,
                        "failed to persist Always confirmation message id"
                    );
                }
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_ALWAYS_CONFIRM_REPLY,
                )
                .await;
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "failed to send Always confirmation buttons; denying permission"
                );
                self.abort_expiry_task(&confirm_key);
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.deny_permission_and_clear_session(
                    &session_id,
                    &permission.request_id,
                    chat_id,
                    PERMISSION_RULE_DELIVERY_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_FAILED_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_permission_always_confirm_callback(
        &self,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let Some(permission) = action.permission.as_ref() else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "Always confirmation pending action has no permission context; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
            .map(str::to_owned)
        else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "Always confirmation pending action has no session; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let own_message_id = action.message_id.or(accepted.message_id());
        match accepted.action() {
            CallbackAction::PermissionAlwaysConfirm => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission always confirm callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_ALWAYS_ALLOWED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            CallbackAction::PermissionAlwaysDeny => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission always deny callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let siblings = self
                    .invalidate_session_permission_actions(&session_id, now)
                    .await;
                self.clear_keyboards_for_actions(&siblings).await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_DENIED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-confirmation callback action matched Always confirmation; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn reply_permission_logged(
        &self,
        session_id: &str,
        request_id: &str,
        decision: PermissionDecision,
        context: &'static str,
    ) -> bool {
        match self
            .opencode
            .reply_permission(session_id, request_id, decision)
            .await
        {
            Ok(()) => {
                tracing::info!(
                    session_id,
                    decision = decision.as_str(),
                    context,
                    "OpenCode permission decision delivered"
                );
                true
            }
            Err(error) => {
                tracing::warn!(
                    session_id,
                    decision = decision.as_str(),
                    context,
                    error = %error,
                    "OpenCode permission decision failed; not retrying"
                );
                false
            }
        }
    }

    async fn invalidate_session_permission_actions(
        &self,
        session_id: &str,
        now: i64,
    ) -> Vec<PendingAction> {
        match lock_store(&self.store).invalidate_pending_permissions_for_session(session_id, now) {
            Ok(actions) => {
                self.abort_expiry_tasks_for_actions(&actions);
                actions
            }
            Err(error) => {
                tracing::warn!(
                    session_id,
                    error = %error,
                    "failed to invalidate pending permission actions for session"
                );
                Vec::new()
            }
        }
    }

    async fn clear_keyboard_best_effort(&self, chat_id: i64, message_id: Option<i64>) {
        let Some(message_id) = message_id.filter(|message_id| *message_id > 0) else {
            return;
        };
        if let Err(error) = self
            .telegram
            .edit_message_reply_markup(chat_id, message_id)
            .await
        {
            tracing::warn!(
                chat_id,
                message_id,
                error = %error,
                "failed to remove Telegram inline keyboard; continuing"
            );
        }
    }

    async fn clear_keyboards_for_actions(&self, actions: &[PendingAction]) {
        for action in actions {
            self.clear_keyboard_best_effort(action.chat_id, action.message_id)
                .await;
        }
    }

    async fn send_notice_best_effort(&self, chat_id: i64, text: &str) {
        if let Err(error) = self.send_text(chat_id, text).await {
            tracing::warn!(
                chat_id,
                error = %error,
                "failed to send Telegram notice"
            );
        }
    }

    async fn deny_permission_and_clear_session(
        &self,
        session_id: &str,
        request_id: &str,
        chat_id: i64,
        notice: &str,
        now: i64,
    ) {
        let delivered = self
            .reply_permission_logged(
                session_id,
                request_id,
                PermissionDecision::Reject,
                "fail-closed permission deny",
            )
            .await;
        let siblings = self
            .invalidate_session_permission_actions(session_id, now)
            .await;
        self.clear_keyboards_for_actions(&siblings).await;
        if !delivered {
            tracing::warn!(
                chat_id,
                session_id,
                "fail-closed permission deny could not be delivered to OpenCode"
            );
        }
        self.send_notice_best_effort(chat_id, notice).await;
    }

    async fn clear_session_permission_actions(&self, session_id: &str) {
        let actions = self
            .invalidate_session_permission_actions(session_id, unix_now())
            .await;
        self.clear_keyboards_for_actions(&actions).await;
    }

    async fn handle_expired_permission_action(
        &self,
        action: PendingAction,
        preclaimed_siblings: Vec<PendingAction>,
    ) {
        self.abort_expiry_tasks_for_actions(&preclaimed_siblings);
        let Some(permission) = action.permission.as_ref() else {
            tracing::warn!(
                chat_id = action.chat_id,
                "expired permission action has no permission context; removing keyboard"
            );
            self.clear_keyboard_best_effort(action.chat_id, action.message_id)
                .await;
            self.clear_keyboards_for_actions(&preclaimed_siblings).await;
            return;
        };
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
            .map(str::to_owned)
        else {
            tracing::warn!(
                chat_id = action.chat_id,
                "expired permission action has no session; removing keyboard"
            );
            self.clear_keyboard_best_effort(action.chat_id, action.message_id)
                .await;
            self.clear_keyboards_for_actions(&preclaimed_siblings).await;
            return;
        };
        let delivered = self
            .reply_permission_logged(
                &session_id,
                &permission.request_id,
                PermissionDecision::Reject,
                "permission expiry",
            )
            .await;
        let extra_siblings = self
            .invalidate_session_permission_actions(&session_id, unix_now())
            .await;
        self.clear_keyboard_best_effort(action.chat_id, action.message_id)
            .await;
        self.clear_keyboards_for_actions(&preclaimed_siblings).await;
        self.clear_keyboards_for_actions(&extra_siblings).await;
        self.send_notice_best_effort(action.chat_id, PERMISSION_EXPIRED_NOTICE)
            .await;
        tracing::info!(
            chat_id = action.chat_id,
            session_id = %session_id,
            decision_delivered = delivered,
            siblings_cleared = preclaimed_siblings.len() + extra_siblings.len(),
            "permission action expired and was denied"
        );
    }

    fn schedule_permission_expiry(self: &Arc<Self>, key: &str, expires_at: i64) {
        let mut tasks = lock_expiry_tasks(&self.expiry_tasks);
        if tasks.contains_key(key) {
            return;
        }
        let dialogue = Arc::clone(self);
        let key_owned = key.to_owned();
        let handle = tokio::spawn(async move {
            dialogue
                .run_permission_expiry_task(&key_owned, expires_at)
                .await;
        });
        tasks.insert(key.to_owned(), handle.abort_handle());
    }

    async fn run_permission_expiry_task(&self, key: &str, expires_at: i64) {
        loop {
            let now = unix_now();
            if now >= expires_at {
                let claimed = { lock_store(&self.store).claim_expired_permission_action(key, now) };
                match claimed {
                    Ok(Some(claimed)) => {
                        tracing::debug!(
                            chat_id = claimed.action.chat_id,
                            "claimed expired permission action"
                        );
                        self.handle_expired_permission_action(claimed.action, claimed.siblings)
                            .await;
                        break;
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            "failed to claim expired permission action"
                        );
                        break;
                    }
                }
            }
            let remaining = u64::try_from(expires_at.saturating_sub(now))
                .unwrap_or(0)
                .max(1);
            tokio::time::sleep(Duration::from_secs(remaining)).await;
        }
        lock_expiry_tasks(&self.expiry_tasks).remove(key);
    }

    fn abort_expiry_task(&self, key: &str) {
        if let Some(handle) = lock_expiry_tasks(&self.expiry_tasks).remove(key) {
            handle.abort();
        }
    }

    fn abort_expiry_tasks_for_actions(&self, actions: &[PendingAction]) {
        for action in actions {
            self.abort_expiry_task(&action.key);
        }
    }

    async fn reconcile_permission_actions(self: &Arc<Self>) -> Result<(), RuntimeError> {
        let actions = lock_store(&self.store).list_unconsumed_permission_actions()?;
        for action in actions {
            let now = unix_now();
            if action.expires_at <= now {
                let claimed =
                    { lock_store(&self.store).claim_expired_permission_action(&action.key, now)? };
                if let Some(claimed) = claimed {
                    self.handle_expired_permission_action(claimed.action, claimed.siblings)
                        .await;
                }
            } else {
                self.schedule_permission_expiry(&action.key, action.expires_at);
            }
        }
        Ok(())
    }

    async fn handle_permission_asked_event(
        self: &Arc<Self>,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        let request = match decode_permission_asked(event) {
            Ok(request) => request,
            Err(error) => {
                tracing::warn!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed permission.asked event"
                );
                return Ok(());
            }
        };
        if request.id.trim().is_empty() || request.session_id.trim().is_empty() {
            tracing::warn!(
                kind = %event.kind,
                "ignored permission.asked event with empty identifiers"
            );
            return Ok(());
        }
        let active_run = { lock_store(&self.store).active_run(&request.session_id)? };
        let Some(run) = active_run else {
            tracing::info!(
                session_id = %request.session_id,
                "permission request for session without an active run ignored"
            );
            return Ok(());
        };
        let chat_id = run.chat_id;
        let Ok(from_id) = u64::try_from(chat_id) else {
            tracing::warn!(
                chat_id,
                session_id = %request.session_id,
                "permission request chat is not a positive private user id; ignoring"
            );
            return Ok(());
        };
        if from_id == 0 {
            tracing::warn!(
                chat_id,
                session_id = %request.session_id,
                "permission request chat is not a positive private user id; ignoring"
            );
            return Ok(());
        }
        if lock_store(&self.store).permission_request_seen(&request.id)? {
            tracing::debug!(
                session_id = %request.session_id,
                "duplicate permission.asked event ignored"
            );
            return Ok(());
        }
        let directory = event
            .location
            .as_ref()
            .and_then(|location| location.get("directory"))
            .and_then(Value::as_str)
            .filter(|directory| !directory.trim().is_empty());
        let rendered = render_permission_request_message(&request, directory);
        let long = permission_message_too_long(&rendered);
        let key = Uuid::new_v4().simple().to_string();
        let now = unix_now();
        let expires_at = now.saturating_add(self.confirmation_ttl_secs);
        if long {
            let filename = format!("{PERMISSION_REQUEST_DOCUMENT_PREFIX}{}.txt", &key[..12]);
            if let Err(error) = self
                .telegram
                .send_document(
                    chat_id,
                    &filename,
                    rendered.plain.as_bytes(),
                    Some(PERMISSION_REQUEST_DOCUMENT_CAPTION),
                    None,
                )
                .await
            {
                tracing::warn!(
                    chat_id,
                    session_id = %request.session_id,
                    error = %error,
                    "failed to deliver full permission request document; denying permission"
                );
                self.deny_permission_and_clear_session(
                    &request.session_id,
                    &request.id,
                    chat_id,
                    PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                return Ok(());
            }
        }
        let pending = NewPendingAction {
            key: key.clone(),
            kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
            chat_id,
            from_id,
            session_id: Some(request.session_id.clone()),
            prompt_text: String::new(),
            message_id: None,
            permission: Some(PendingPermission {
                request_id: request.id.clone(),
                action: request.action.clone(),
                resources: request.resources.clone(),
                save: request.save.clone(),
            }),
            created_at: now,
            expires_at,
        };
        match lock_store(&self.store).create_pending_action(&pending) {
            Ok(_) => {}
            Err(StoreError::PendingActionExists) => {
                tracing::debug!(
                    session_id = %request.session_id,
                    "duplicate active permission request ignored"
                );
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
        self.schedule_permission_expiry(&key, expires_at);

        let once_data = permission_callback_data(CallbackAction::PermissionOnce, &key)?;
        let always_data = permission_callback_data(CallbackAction::PermissionAlways, &key)?;
        let deny_data = permission_callback_data(CallbackAction::PermissionDeny, &key)?;
        let buttons = vec![
            vec![
                InlineButton::new(PERMISSION_ONCE_BUTTON_TEXT, once_data),
                InlineButton::new(PERMISSION_ALWAYS_BUTTON_TEXT, always_data),
            ],
            vec![InlineButton::new(PERMISSION_DENY_BUTTON_TEXT, deny_data)],
        ];
        let send_result = if long {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    PERMISSION_REQUEST_DOCUMENT_PROMPT,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        } else {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    &rendered.html,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        };
        match send_result {
            Ok(message_id) => {
                if let Err(error) =
                    lock_store(&self.store).set_pending_action_message_id(&key, message_id)
                {
                    tracing::warn!(
                        chat_id,
                        session_id = %request.session_id,
                        error = %error,
                        "failed to persist permission message id"
                    );
                }
                tracing::info!(
                    chat_id,
                    session_id = %request.session_id,
                    action = %request.action,
                    document = long,
                    "permission request buttons sent"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id = %request.session_id,
                    error = %error,
                    "failed to send permission buttons; denying permission"
                );
                self.abort_expiry_task(&key);
                self.deny_permission_and_clear_session(
                    &request.session_id,
                    &request.id,
                    chat_id,
                    PERMISSION_REQUEST_DELIVERY_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_permission_replied_event(
        &self,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        let replied = match decode_permission_replied(event) {
            Ok(replied) => replied,
            Err(error) => {
                tracing::warn!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed permission.replied event"
                );
                return Ok(());
            }
        };
        if replied.session_id.trim().is_empty() || replied.request_id.trim().is_empty() {
            tracing::warn!(
                kind = %event.kind,
                "ignored permission.replied event with empty identifiers"
            );
            return Ok(());
        }
        let now = unix_now();
        let actions = {
            let store = lock_store(&self.store);
            if replied.reply == "reject" {
                let mut actions =
                    store.invalidate_pending_permissions_for_session(&replied.session_id, now)?;
                let extra =
                    store.invalidate_pending_permissions_for_request(&replied.request_id, now)?;
                for action in extra {
                    if !actions.iter().any(|existing| existing.key == action.key) {
                        actions.push(action);
                    }
                }
                actions
            } else {
                store.invalidate_pending_permissions_for_request(&replied.request_id, now)?
            }
        };
        self.abort_expiry_tasks_for_actions(&actions);
        self.clear_keyboards_for_actions(&actions).await;
        tracing::debug!(
            session_id = %replied.session_id,
            reply = %replied.reply,
            invalidated = actions.len(),
            "permission.replied event cleaned local actions"
        );
        Ok(())
    }

    fn enqueue_queued_prompt(
        &self,
        chat_id: i64,
        session_id: &str,
        prompt_text: String,
        prompt_message_id: String,
        priority: i64,
        created_at: i64,
    ) -> Result<(), StoreError> {
        lock_store(&self.store).enqueue_prompt(&NewQueuedPrompt {
            chat_id,
            session_id: session_id.to_owned(),
            prompt_text,
            prompt_message_id,
            priority,
            created_at,
        })?;
        Ok(())
    }

    async fn answer_callback_best_effort(&self, callback_query_id: &str, text: &str) {
        if let Err(error) = self
            .telegram
            .answer_callback_query(callback_query_id, Some(text))
            .await
        {
            tracing::warn!(
                error = %error,
                "failed to answer Telegram callback query; continuing"
            );
        }
    }

    async fn start_next_queued_if_idle(&self, session_id: &str) -> Result<(), RuntimeError> {
        if self.is_canceling(session_id) || self.is_in_flight(session_id) {
            return Ok(());
        }

        let started = {
            let _start_guard = lock_queue_start(&self.queue_start_lock);
            if self.is_canceling(session_id) || self.is_in_flight(session_id) {
                return Ok(());
            }
            let store = lock_store(&self.store);
            if store.active_run(session_id)?.is_some() {
                return Ok(());
            }
            let Some(queued) = store.dequeue_next_prompt(session_id)? else {
                return Ok(());
            };
            self.mark_in_flight(session_id);
            let created = store.create_run(
                queued.chat_id,
                session_id,
                Some(&queued.prompt_message_id),
                unix_now(),
            );
            match created {
                Ok(run) => QueuedStart::Started(run, queued),
                Err(StoreError::ActiveRunExists { .. }) => {
                    let requeued = store.enqueue_prompt(&new_queued_prompt_from_record(&queued));
                    drop(store);
                    self.clear_in_flight(session_id);
                    if let Err(error) = requeued {
                        tracing::error!(
                            session_id,
                            error = %error,
                            "failed to requeue prompt after active-run race"
                        );
                        return Err(error.into());
                    }
                    QueuedStart::Skipped
                }
                Err(error) => {
                    let requeued = store.enqueue_prompt(&new_queued_prompt_from_record(&queued));
                    drop(store);
                    self.clear_in_flight(session_id);
                    if let Err(requeue_error) = requeued {
                        tracing::error!(
                            session_id,
                            error = %requeue_error,
                            "failed to restore queued prompt after store error"
                        );
                    }
                    return Err(error.into());
                }
            }
        };
        let QueuedStart::Started(run, queued) = started else {
            return Ok(());
        };

        let request = PromptRequest {
            id: Some(queued.prompt_message_id.clone()),
            text: queued.prompt_text,
            delivery: Delivery::Queue,
            resume: Some(true),
        };
        let result = self.opencode.prompt(session_id, &request).await;
        match result {
            Ok(_) => {
                self.clear_in_flight(session_id);
                tracing::info!(
                    chat_id = queued.chat_id,
                    run_id = run.id,
                    session_id,
                    "queued prompt accepted by OpenCode"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id = queued.chat_id,
                    run_id = run.id,
                    session_id,
                    error = %error,
                    "queued OpenCode prompt failed; run will not be retried automatically"
                );
                let transition = self.transition_run(run.id, RunStatus::Failed);
                self.clear_in_flight(session_id);
                transition?;
                if let Err(notice_error) = self.send_text(queued.chat_id, PROMPT_FAILED_REPLY).await
                {
                    tracing::warn!(
                        chat_id = queued.chat_id,
                        run_id = run.id,
                        error = %notice_error,
                        "failed to send queued prompt failure notice"
                    );
                }
                Ok(())
            }
        }
    }

    async fn handle_cancel(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let session_id = { lock_store(&self.store).get_session(chat_id)? };
        let Some(session_id) = session_id else {
            return self.reply(chat_id, CANCEL_NO_ACTIVE_REPLY).await;
        };
        let active = { lock_store(&self.store).active_run(&session_id)?.is_some() };
        if !active {
            return self.reply(chat_id, CANCEL_NO_ACTIVE_REPLY).await;
        }

        self.mark_canceling(&session_id);
        let interrupt_result = self.opencode.interrupt(&session_id, false).await;
        match interrupt_result {
            Ok(_) => {
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    "OpenCode interrupt requested by /cancel"
                );
                let cleared = {
                    let store = lock_store(&self.store);
                    store.clear_queued_prompts(&session_id)
                };
                self.clear_canceling(&session_id);
                let cleared = match cleared {
                    Ok(cleared) => cleared,
                    Err(error) => return Err(error.into()),
                };
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    cleared_queued = cleared,
                    "cancellation requested; queued prompts cleared"
                );
                if let Err(error) = self.start_next_queued_if_idle(&session_id).await {
                    tracing::warn!(
                        chat_id,
                        session_id = %session_id,
                        error = %error,
                        "failed to start queued prompt after cancellation cleanup"
                    );
                }
                self.reply(chat_id, CANCEL_REQUESTED_REPLY).await
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "OpenCode interrupt failed for /cancel; leaving run and queue unchanged"
                );
                self.clear_canceling(&session_id);
                if let Err(start_error) = self.start_next_queued_if_idle(&session_id).await {
                    tracing::warn!(
                        chat_id,
                        session_id = %session_id,
                        error = %start_error,
                        "failed to drain queue after interrupt error"
                    );
                }
                self.reply(chat_id, CANCEL_FAILED_REPLY).await
            }
        }
    }

    /// Handles one OpenCode SSE event.
    ///
    /// Permission events drive the one-time confirmation UI; terminal
    /// execution events finalize active runs; unknown, form (Phase 3.2), and
    /// unrelated events are ignored at debug level without logging payloads.
    pub async fn handle_server_event(
        self: &Arc<Self>,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        match event.kind.as_str() {
            "permission.asked" => return self.handle_permission_asked_event(event).await,
            "permission.replied" => return self.handle_permission_replied_event(event).await,
            kind if kind.starts_with("form.") => {
                tracing::debug!(kind, "ignored OpenCode form event (Phase 3.2)");
                return Ok(());
            }
            _ => {}
        }
        let target = match event.kind.as_str() {
            "session.execution.succeeded" => Some(RunStatus::Done),
            "session.execution.failed" => Some(RunStatus::Failed),
            "session.execution.interrupted" => Some(RunStatus::Aborted),
            _ => None,
        };
        let Some(target) = target else {
            tracing::debug!(kind = %event.kind, "ignored OpenCode event");
            return Ok(());
        };
        let Some(session_id) = session_id_from_event(event) else {
            tracing::debug!(kind = %event.kind, "OpenCode execution event has no session id");
            return Ok(());
        };
        let active_run = { lock_store(&self.store).active_run(session_id)? };
        let Some(run) = active_run else {
            tracing::debug!(
                kind = %event.kind,
                session_id,
                "OpenCode event for session without an active run ignored"
            );
            return Ok(());
        };
        if !self.try_begin_finalization(run.id) {
            tracing::debug!(
                run_id = run.id,
                kind = %event.kind,
                "run is already being finalized; ignoring duplicate event"
            );
            return Ok(());
        }

        let result = if target == RunStatus::Done {
            match self.opencode.session_messages(session_id).await {
                Ok(messages) => {
                    let outcome = classify_turn(&messages, run.prompt_message_id.as_deref());
                    if matches!(outcome, RunOutcome::Incomplete) {
                        // A stale/duplicate success event for an earlier turn
                        // can arrive after a queued prompt started a new active
                        // run. Leave the active run untouched for a real event
                        // or reconciliation instead of failing it.
                        tracing::debug!(
                            run_id = run.id,
                            session_id,
                            "success event does not match a completed active turn; leaving run active"
                        );
                        Ok(())
                    } else {
                        self.apply_outcome(&run, outcome).await
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        run_id = run.id,
                        session_id,
                        error = %error,
                        "failed to fetch session messages for completed run; leaving run active for reconciliation"
                    );
                    Ok(())
                }
            }
        } else {
            let notice = if target == RunStatus::Aborted {
                RUN_ABORTED_NOTICE
            } else {
                RUN_FAILED_NOTICE
            };
            self.fail_or_abort_run(&run, target, notice).await
        };
        self.end_finalization(run.id);
        result
    }

    /// Reconciles all active runs with the OpenCode backend.
    ///
    /// Called on every SSE (re)connect and after a daemon restart. Active
    /// sessions remain untouched; runs whose session is no longer active in
    /// OpenCode are finalized from session messages. Reconciliation never
    /// re-sends the active prompt (no automatic prompt replay); after a
    /// reconciled run reaches a terminal state, the same queue-continuation
    /// helper as the SSE path may dispatch a locally queued follow-up prompt
    /// once, if one exists.
    pub async fn reconcile(self: &Arc<Self>) -> Result<(), RuntimeError> {
        self.reconcile_permission_actions().await?;
        let runs: Vec<RunRecord> = lock_store(&self.store)
            .active_runs()?
            .into_iter()
            .filter(|run| !self.is_in_flight(&run.session_id))
            .collect();
        if runs.is_empty() {
            return Ok(());
        }
        let active_sessions = match self.opencode.active_sessions().await {
            Ok(sessions) => sessions,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "OpenCode active-session query failed; skipping reconciliation"
                );
                return Ok(());
            }
        };
        for run in runs {
            if active_sessions.iter().any(|id| id == &run.session_id) {
                continue;
            }
            if !self.try_begin_finalization(run.id) {
                tracing::debug!(
                    run_id = run.id,
                    "run is already being finalized; skipping reconciliation pass for it"
                );
                continue;
            }
            let result = match self.opencode.session_messages(&run.session_id).await {
                Ok(messages) => {
                    let outcome = classify_turn(&messages, run.prompt_message_id.as_deref());
                    self.apply_outcome(&run, outcome).await
                }
                Err(error) => {
                    tracing::warn!(
                        run_id = run.id,
                        session_id = %run.session_id,
                        error = %error,
                        "failed to fetch session messages during reconciliation"
                    );
                    Ok(())
                }
            };
            self.end_finalization(run.id);
            result?;
        }
        Ok(())
    }

    async fn apply_outcome(
        &self,
        run: &RunRecord,
        outcome: RunOutcome,
    ) -> Result<(), RuntimeError> {
        match outcome {
            RunOutcome::Succeeded(Some(text)) => {
                if !self.run_is_active(run.id)? {
                    tracing::debug!(
                        run_id = run.id,
                        "run is no longer active; skipping final delivery"
                    );
                    return Ok(());
                }
                match self.send_assistant_answer(run.chat_id, &text).await {
                    Ok(()) => {
                        let changed = self.transition_run(run.id, RunStatus::Done)?;
                        tracing::info!(
                            run_id = run.id,
                            chat_id = run.chat_id,
                            changed,
                            "final answer delivered"
                        );
                        if changed {
                            self.clear_session_permission_actions(&run.session_id).await;
                            self.start_next_queued_if_idle(&run.session_id).await?;
                        }
                    }
                    Err(error) => {
                        tracing::warn!(
                            run_id = run.id,
                            chat_id = run.chat_id,
                            error = %error,
                            "failed to deliver final answer; leaving run active for reconciliation"
                        );
                    }
                }
                Ok(())
            }
            RunOutcome::Succeeded(None) => {
                self.fail_or_abort_run(run, RunStatus::Failed, RUN_NO_ANSWER_NOTICE)
                    .await
            }
            RunOutcome::Failed => {
                self.fail_or_abort_run(run, RunStatus::Failed, RUN_FAILED_NOTICE)
                    .await
            }
            RunOutcome::Aborted => {
                self.fail_or_abort_run(run, RunStatus::Aborted, RUN_ABORTED_NOTICE)
                    .await
            }
            RunOutcome::Incomplete => {
                self.fail_or_abort_run(
                    run,
                    RunStatus::Failed,
                    RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE,
                )
                .await
            }
        }
    }

    async fn fail_or_abort_run(
        &self,
        run: &RunRecord,
        target: RunStatus,
        notice: &str,
    ) -> Result<(), RuntimeError> {
        let changed = self.transition_run(run.id, target)?;
        if !changed {
            return Ok(());
        }
        tracing::info!(
            run_id = run.id,
            chat_id = run.chat_id,
            status = target.as_str(),
            "run finalized"
        );
        self.clear_session_permission_actions(&run.session_id).await;
        if let Err(error) = self.send_text(run.chat_id, notice).await {
            tracing::warn!(
                run_id = run.id,
                chat_id = run.chat_id,
                error = %error,
                "failed to send run notice"
            );
        }
        self.start_next_queued_if_idle(&run.session_id).await
    }

    fn transition_run(&self, run_id: i64, target: RunStatus) -> Result<bool, StoreError> {
        let now = unix_now();
        let store = lock_store(&self.store);
        let Some(run) = store.get_run(run_id)? else {
            return Ok(false);
        };
        if run.status.is_terminal() {
            return Ok(false);
        }
        if run.status == RunStatus::AwaitingInput
            && target == RunStatus::Done
            && !store.transition_run(run_id, RunStatus::Running, now)?
        {
            return Ok(false);
        }
        match store.transition_run(run_id, target, now) {
            Ok(changed) => Ok(changed),
            Err(StoreError::InvalidRunTransition { from, to }) => {
                tracing::debug!(run_id, from = %from, to = %to, "skipping invalid run transition");
                Ok(false)
            }
            Err(error) => Err(error),
        }
    }

    fn run_is_active(&self, run_id: i64) -> Result<bool, StoreError> {
        let store = lock_store(&self.store);
        Ok(store
            .get_run(run_id)?
            .is_some_and(|run| run.status.is_active()))
    }

    fn mark_in_flight(&self, session_id: &str) {
        lock_session_set(&self.in_flight_prompts).insert(session_id.to_owned());
    }

    fn clear_in_flight(&self, session_id: &str) {
        lock_session_set(&self.in_flight_prompts).remove(session_id);
    }

    fn is_in_flight(&self, session_id: &str) -> bool {
        lock_session_set(&self.in_flight_prompts).contains(session_id)
    }

    fn mark_canceling(&self, session_id: &str) {
        lock_session_set(&self.canceling_sessions).insert(session_id.to_owned());
    }

    fn clear_canceling(&self, session_id: &str) {
        lock_session_set(&self.canceling_sessions).remove(session_id);
    }

    fn is_canceling(&self, session_id: &str) -> bool {
        lock_session_set(&self.canceling_sessions).contains(session_id)
    }

    fn try_begin_finalization(&self, run_id: i64) -> bool {
        lock_run_set(&self.finalizing_runs).insert(run_id)
    }

    fn end_finalization(&self, run_id: i64) {
        lock_run_set(&self.finalizing_runs).remove(&run_id);
    }
}

pub(crate) fn lock_store(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_queue_start(lock: &Mutex<()>) -> MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_session_set(set: &Mutex<HashSet<String>>) -> MutexGuard<'_, HashSet<String>> {
    set.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_run_set(set: &Mutex<HashSet<i64>>) -> MutexGuard<'_, HashSet<i64>> {
    set.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_expiry_tasks(
    tasks: &Mutex<HashMap<String, AbortHandle>>,
) -> MutexGuard<'_, HashMap<String, AbortHandle>> {
    tasks.lock().unwrap_or_else(PoisonError::into_inner)
}

fn new_queued_prompt_from_record(queued: &QueuedPrompt) -> NewQueuedPrompt {
    NewQueuedPrompt {
        chat_id: queued.chat_id,
        session_id: queued.session_id.clone(),
        prompt_text: queued.prompt_text.clone(),
        prompt_message_id: queued.prompt_message_id.clone(),
        priority: queued.priority,
        created_at: queued.created_at,
    }
}

fn is_html_parse_rejection(error: &TelegramError) -> bool {
    match error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } if *error_code == 400 => {
            let description = description.to_ascii_lowercase();
            ["parse", "entit", "tag", "html"]
                .iter()
                .any(|needle| description.contains(needle))
        }
        _ => false,
    }
}

fn status_label(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "running",
        RunStatus::AwaitingInput => "awaiting input",
        RunStatus::Done => "done",
        RunStatus::Failed => "failed",
        RunStatus::Aborted => "aborted",
    }
}

fn session_id_from_event(event: &ServerEvent) -> Option<&str> {
    event
        .data
        .get("sessionID")
        .and_then(Value::as_str)
        .filter(|session_id| !session_id.is_empty())
        .or_else(|| {
            event
                .durable
                .as_ref()
                .and_then(|durable| durable.get("aggregateID"))
                .and_then(Value::as_str)
                .filter(|session_id| !session_id.is_empty())
        })
}

/// Classifies the newest turn in an OpenCode message list (newest-first).
///
/// The turn is the prefix of messages before the newest `user` message. When
/// `expected_prompt_id` is set, the newest `user` message must exist and carry
/// that client prompt ID, so an older completed turn is never mistaken for the
/// result of a newer run that was never delivered. A terminal `idle` outcome
/// decides success/failure/interruption; otherwise assistant error/finish
/// metadata is inspected, and a partial assistant message without a terminal
/// marker is classified as incomplete.
pub(crate) fn classify_turn(
    messages: &[SessionMessage],
    expected_prompt_id: Option<&str>,
) -> RunOutcome {
    let user_index = messages.iter().position(|message| message.kind == "user");
    if let Some(expected) = expected_prompt_id {
        let Some(user_index) = user_index else {
            return RunOutcome::Incomplete;
        };
        if messages[user_index].id != expected {
            return RunOutcome::Incomplete;
        }
    }
    let turn_end = user_index.unwrap_or(messages.len());
    let turn = &messages[..turn_end];

    if let Some(idle) = turn.iter().find(|message| message.kind == "idle") {
        return match idle.outcome.as_deref() {
            Some("succeeded") => RunOutcome::Succeeded(assistant_text(turn)),
            Some("interrupted") => RunOutcome::Aborted,
            Some("failed") => RunOutcome::Failed,
            _ => RunOutcome::Failed,
        };
    }

    for message in turn.iter().filter(|message| message.kind == "assistant") {
        if let Some(error) = &message.error {
            return if error.kind == "aborted" {
                RunOutcome::Aborted
            } else {
                RunOutcome::Failed
            };
        }
        if message.finish.as_deref() == Some("error") {
            return RunOutcome::Failed;
        }
    }

    if turn
        .iter()
        .any(|message| message.kind == "assistant" && message.finish.is_some())
    {
        return RunOutcome::Succeeded(assistant_text(turn));
    }

    RunOutcome::Incomplete
}

struct PermissionMessage {
    plain: String,
    html: String,
}

fn render_permission_request_message(
    request: &PermissionRequest,
    directory: Option<&str>,
) -> PermissionMessage {
    let mut plain = String::from("Permission request\n");
    let mut html = String::from("<b>Permission request</b>\n");
    plain.push_str(&format!("Action: {}\n", request.action));
    html.push_str(&format!(
        "Action: <code>{}</code>\n",
        escape_html_text(&request.action)
    ));
    if let Some(directory) = directory {
        plain.push_str(&format!("Working directory: {directory}\n"));
        html.push_str(&format!(
            "Working directory: <code>{}</code>\n",
            escape_html_text(directory)
        ));
    }
    if request.resources.is_empty() {
        plain.push_str("Resources: (none reported)\n");
        html.push_str("Resources: (none reported)\n");
    } else {
        let multiple = request.resources.len() > 1;
        for (index, resource) in request.resources.iter().enumerate() {
            let label = if multiple {
                format!("Resource {}:", index + 1)
            } else if request.action == "shell" {
                "Command:".to_owned()
            } else {
                "Resource:".to_owned()
            };
            plain.push_str(&format!("{label}\n{resource}\n"));
            html.push_str(&format!(
                "{label}\n<pre>{}</pre>\n",
                escape_html_text(resource)
            ));
        }
    }
    if request.save.is_empty() {
        plain.push_str("Always rule(s): (none reported)\n");
        html.push_str("Always rule(s): (none reported)\n");
    } else {
        plain.push_str("Always rule(s):\n");
        html.push_str("Always rule(s):\n");
        for pattern in &request.save {
            let rule = format!("Always allow: {} {pattern}", request.action);
            plain.push_str(&format!("{rule}\n"));
            html.push_str(&format!("<pre>{}</pre>\n", escape_html_text(&rule)));
        }
    }
    if let Some(metadata) = &request.metadata
        && !metadata.is_null()
        && let Ok(rendered) = serde_json::to_string_pretty(metadata)
    {
        plain.push_str(&format!("Details:\n{rendered}\n"));
        html.push_str(&format!(
            "Details:\n<pre>{}</pre>\n",
            escape_html_text(&rendered)
        ));
    }
    PermissionMessage {
        plain: plain.trim_end().to_owned(),
        html: html.trim_end().to_owned(),
    }
}

fn render_permission_rule_message(permission: &PendingPermission) -> PermissionMessage {
    let mut plain = String::from(
        "Confirm Always rule\nOpenCode will save the following rule(s) for the current project:\n",
    );
    let mut html = String::from(
        "<b>Confirm Always rule</b>\nOpenCode will save the following rule(s) for the current project:\n",
    );
    if permission.save.is_empty() {
        let line = "(OpenCode reported no saved rule pattern for this request.)";
        plain.push_str(line);
        html.push_str(line);
    } else {
        for pattern in &permission.save {
            let rule = format!("Always allow: {} {pattern}", permission.action);
            plain.push_str(&format!("{rule}\n"));
            html.push_str(&format!("<pre>{}</pre>\n", escape_html_text(&rule)));
        }
    }
    PermissionMessage {
        plain: plain.trim_end().to_owned(),
        html: html.trim_end().to_owned(),
    }
}

fn permission_message_too_long(message: &PermissionMessage) -> bool {
    utf16_len(&message.html) > PERMISSION_SAFE_MESSAGE_UTF16_UNITS
        || utf16_len(&message.plain) > PERMISSION_SAFE_MESSAGE_UTF16_UNITS
}

fn permission_callback_data(action: CallbackAction, key: &str) -> Result<String, StoreError> {
    action
        .callback_data(key)
        .map_err(|_| StoreError::InvalidData("invalid generated callback key"))
}

fn expected_kind_for_callback(action: CallbackAction) -> Option<&'static str> {
    match action {
        CallbackAction::Queue | CallbackAction::InterruptAndSend => {
            Some(PENDING_ACTION_KIND_BUSY_CHOICE)
        }
        CallbackAction::PermissionOnce
        | CallbackAction::PermissionAlways
        | CallbackAction::PermissionDeny => Some(PENDING_ACTION_KIND_PERMISSION_CHOICE),
        CallbackAction::PermissionAlwaysConfirm | CallbackAction::PermissionAlwaysDeny => {
            Some(PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM)
        }
    }
}

fn opencode_permission_decision(choice: PermissionDecisionChoice) -> PermissionDecision {
    match choice {
        PermissionDecisionChoice::Once => PermissionDecision::Once,
        PermissionDecisionChoice::Always => PermissionDecision::Always,
        PermissionDecisionChoice::Reject => PermissionDecision::Reject,
    }
}

fn permission_decision_for_action(action: CallbackAction) -> Option<PermissionDecision> {
    action
        .permission_decision()
        .map(opencode_permission_decision)
}

/// Splits text into chunks of at most `max_chars` characters.
///
/// Splits only at UTF-8 character boundaries and prefers a newline near the
/// limit when one exists inside the window. Empty input returns no chunks.
pub fn split_message(text: &str, max_chars: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let max_chars = max_chars.max(1);
    let mut chunks = Vec::new();
    let mut remaining = text;
    while !remaining.is_empty() {
        if remaining.chars().count() <= max_chars {
            chunks.push(remaining.to_owned());
            break;
        }
        let boundary = remaining
            .char_indices()
            .nth(max_chars)
            .map_or(remaining.len(), |(index, _)| index);
        let window = &remaining[..boundary];
        let split_at = window
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(boundary);
        chunks.push(remaining[..split_at].to_owned());
        remaining = &remaining[split_at..];
    }
    chunks
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}
