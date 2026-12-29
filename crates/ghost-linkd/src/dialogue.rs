//! OpenCode-aware Telegram dialogue handling and run reconciliation.
//!
//! [`Dialogue`] translates admitted Telegram updates into OpenCode session
//! creation and prompt calls, enforces one active run per session, and
//! finalizes runs from OpenCode SSE events or reconciliation. It never logs
//! message text, prompts, or credentials: logs carry identifiers, statuses,
//! and counts only.
//!
//! Shared state is an `Arc<Mutex<Store>>`; the mutex is never held across an
//! `.await`, so the Telegram polling loop and the OpenCode event loop can run
//! concurrently on the same runtime without blocking each other.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use ghost_link_core::{AcceptedUpdate, Command, RunStatus};
use ghost_link_opencode::{
    CreateSessionRequest, Delivery, OpencodeClient, PromptRequest, ServerEvent, SessionLocation,
    SessionMessage, assistant_text,
};
use ghost_link_store::{RunRecord, Store, StoreError};
use ghost_link_tg::{TelegramClient, TelegramError};
use serde_json::Value;
use thiserror::Error;
use uuid::Uuid;

/// Maximum number of characters Telegram accepts in one text message.
pub const TELEGRAM_MAX_MESSAGE_CHARS: usize = 4096;

/// Static greeting for `/start`.
pub const START_REPLY: &str = "GhostLink is running. Use /help to see available commands.";
/// Static help text for `/help`.
pub const HELP_REPLY: &str = "/start — show greeting\n/help — show this help\n/new — start a new OpenCode session\n/status — show GhostLink status\nSend any text to prompt the current session.";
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
/// Reply when a prompt arrives while a run is already active for the session.
pub const BUSY_SESSION_REPLY: &str = "A run is already active for this session. Please wait for it to finish before sending another message.";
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

/// Shared dialogue state used by the Telegram poller and event loop.
pub struct Dialogue {
    telegram: Arc<TelegramClient>,
    opencode: Arc<OpencodeClient>,
    store: Arc<Mutex<Store>>,
    default_project: PathBuf,
    in_flight_prompts: Mutex<HashSet<String>>,
}

impl Dialogue {
    /// Creates dialogue state around the shared adapters and store.
    ///
    /// `default_project` is the trusted project directory used for `/new`
    /// until project selection commands exist.
    pub fn new(
        telegram: Arc<TelegramClient>,
        opencode: Arc<OpencodeClient>,
        store: Arc<Mutex<Store>>,
        default_project: PathBuf,
    ) -> Self {
        Self {
            telegram,
            opencode,
            store,
            default_project,
            in_flight_prompts: Mutex::new(HashSet::new()),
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
            None => self.handle_plain_text(accepted).await,
        }
    }

    /// Sends a plain text message to Telegram, splitting long text into chunks
    /// of at most [`TELEGRAM_MAX_MESSAGE_CHARS`] characters.
    pub async fn send_text(&self, chat_id: i64, text: &str) -> Result<(), TelegramError> {
        for chunk in split_message(text, TELEGRAM_MAX_MESSAGE_CHARS) {
            self.telegram.send_message(chat_id, &chunk).await?;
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

        let has_active_run = { lock_store(&self.store).active_run(&session)?.is_some() };
        if has_active_run {
            return self.reply(chat_id, BUSY_SESSION_REPLY).await;
        }

        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        self.mark_in_flight(&session);
        let created_run =
            lock_store(&self.store).create_run(chat_id, &session, Some(&prompt_id), unix_now());
        let run = match created_run {
            Ok(run) => run,
            Err(StoreError::ActiveRunExists { .. }) => {
                self.clear_in_flight(&session);
                return self.reply(chat_id, BUSY_SESSION_REPLY).await;
            }
            Err(error) => {
                self.clear_in_flight(&session);
                return Err(error.into());
            }
        };

        let request = PromptRequest {
            id: Some(prompt_id),
            text: text.to_owned(),
            delivery: Delivery::Queue,
            resume: Some(true),
        };
        let result = self.opencode.prompt(&session, &request).await;
        self.clear_in_flight(&session);

        match result {
            Ok(_) => {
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
                self.transition_run(run.id, RunStatus::Failed)?;
                self.reply(chat_id, PROMPT_FAILED_REPLY).await
            }
        }
    }

    /// Handles one OpenCode SSE event. Only terminal execution events affect
    /// state; unknown or unrelated events are ignored at debug level.
    pub async fn handle_server_event(&self, event: &ServerEvent) -> Result<(), RuntimeError> {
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

        if target == RunStatus::Done {
            match self.opencode.session_messages(session_id).await {
                Ok(messages) => {
                    let outcome = classify_turn(&messages, run.prompt_message_id.as_deref());
                    self.apply_outcome(&run, outcome).await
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
        }
    }

    /// Reconciles all active runs with the OpenCode backend.
    ///
    /// Called on every SSE (re)connect and after a daemon restart. Active
    /// sessions remain untouched; runs whose session is no longer active in
    /// OpenCode are finalized from session messages. This method never calls
    /// `prompt`, so reconciliation can never replay a prompt.
    pub async fn reconcile(&self) -> Result<(), RuntimeError> {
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
            match self.opencode.session_messages(&run.session_id).await {
                Ok(messages) => {
                    let outcome = classify_turn(&messages, run.prompt_message_id.as_deref());
                    self.apply_outcome(&run, outcome).await?;
                }
                Err(error) => {
                    tracing::warn!(
                        run_id = run.id,
                        session_id = %run.session_id,
                        error = %error,
                        "failed to fetch session messages during reconciliation"
                    );
                }
            }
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
                match self.send_text(run.chat_id, &text).await {
                    Ok(()) => {
                        let changed = self.transition_run(run.id, RunStatus::Done)?;
                        tracing::info!(
                            run_id = run.id,
                            chat_id = run.chat_id,
                            changed,
                            "final answer delivered"
                        );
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
        if let Err(error) = self.send_text(run.chat_id, notice).await {
            tracing::warn!(
                run_id = run.id,
                chat_id = run.chat_id,
                error = %error,
                "failed to send run notice"
            );
        }
        Ok(())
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
        lock_in_flight(&self.in_flight_prompts).insert(session_id.to_owned());
    }

    fn clear_in_flight(&self, session_id: &str) {
        lock_in_flight(&self.in_flight_prompts).remove(session_id);
    }

    fn is_in_flight(&self, session_id: &str) -> bool {
        lock_in_flight(&self.in_flight_prompts).contains(session_id)
    }
}

pub(crate) fn lock_store(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_in_flight(in_flight: &Mutex<HashSet<String>>) -> MutexGuard<'_, HashSet<String>> {
    in_flight.lock().unwrap_or_else(PoisonError::into_inner)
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
