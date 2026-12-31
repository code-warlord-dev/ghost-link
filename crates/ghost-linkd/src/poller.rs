//! Telegram long-polling loop with SQLite inbox persistence and dialogue dispatch.
//!
//! The poller preserves the Phase 2.1 ordering guarantees for messages:
//!
//! 1. Fetch updates with `getUpdates` using the current offset.
//! 2. Unsupported updates advance the offset immediately; rejected messages
//!    and callbacks (missing sender, not allowlisted, not a private chat, or
//!    malformed callback data) advance the offset silently with no inbox row,
//!    no store mutation, and no reply.
//! 3. Admitted messages are inserted into the SQLite inbox first. Only after
//!    the insert call returns is the offset advanced, and only newly inserted
//!    rows are queued for dispatch; duplicate `update_id` values are ignored.
//! 4. Newly inserted rows are transitioned `received` -> `dispatching`, handed
//!    to the OpenCode-aware [`Dialogue`] handler, and on success marked `done`.
//!
//! Callback queries are deliberately not inserted into `inbox`: its schema
//! stores admitted message text, and callbacks carry only a short action key.
//! For callbacks the atomic, one-time, TTL-bound `pending_actions` take is the
//! exactly-once guard. An admitted callback is handed to
//! [`Dialogue::handle_callback`] and only then is its offset acknowledged;
//! rejected callbacks are acknowledged silently. A duplicate callback update
//! redelivery cannot execute an action twice because the pending action is
//! already consumed.
//!
//! Native draft-stop updates (`stopped_message_generation`) are also not
//! inserted into `inbox`: they carry no sender or message text. They pass
//! [`admit_stopped_generation`] first (private chat + allowlisted numeric
//! `chat.id` + positive `draft_id`); rejected updates are acknowledged
//! silently. An accepted stop is handed to
//! [`Dialogue::handle_stopped_generation`] and only then is its offset
//! acknowledged. Duplicate/replayed stops are safe because the dialogue only
//! interrupts an active run whose ID equals `draft_id` and whose owner chat
//! matches, and claims each native stop at most once.
//!
//! Telegram only confirms an offset when it is sent in the *next*
//! `getUpdates` call; `poll_once` does not call `getUpdates` again after
//! dispatching. Logs carry identifiers, statuses, and counts only; message
//! text and callback keys are never logged.
//!
//! Informational replies are enqueued in the durable SQLite outbox, so a
//! Telegram outage does not fail polling; the outbox worker retries them later.
//! Direct action-bearing Telegram sends (busy/permission/form keyboards and
//! documents) still fail closed: on such a failure the row stays `dispatching`
//! (and later rows in the same batch stay `received`), `poll_once` returns an
//! error, and the outer loop backs off. A prompt API failure is handled inside
//! the dialogue handler: the run is marked `failed`, the user receives an
//! honest reply, and the prompt is never retried automatically.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ghost_link_core::{
    Admission, CallbackAdmission, StoppedGenerationAdmission, admit_callback,
    admit_stopped_generation, admit_update,
};
use ghost_link_store::{NewInboxEntry, NewOutboxMessage, RUNTIME_STATE_LAST_POLL_AT};
use ghost_link_tg::{TelegramClient, TelegramError, Update};
use thiserror::Error;

use crate::dialogue::{Dialogue, RuntimeError, lock_store};
use crate::outbox::unix_ms_now;

/// Update types requested from Telegram long polling.
pub const ALLOWED_UPDATES: &[&str] = &["message", "callback_query", "stopped_message_generation"];
/// Long-polling timeout passed to `getUpdates`, in seconds.
pub const DEFAULT_POLL_TIMEOUT_SECS: u64 = 25;
/// Offline gap threshold after which the owner is warned once, in seconds (24 hours).
pub const OFFLINE_GAP_REPORT_SECS: i64 = 24 * 60 * 60;
/// Outbox notice text for an offline gap longer than 24 hours.
pub const OFFLINE_GAP_NOTICE: &str = "GhostLink was offline for more than 24 hours. Telegram may have dropped updates sent during that time. Older messages that still arrive will be confirmed before running.";

/// Returns whether a polling contact gap is strictly longer than `threshold_secs`.
///
/// Future timestamps (clock skew) are never treated as a gap. Arithmetic is
/// done in `i128`, so extreme timestamps cannot overflow.
pub fn offline_gap_exceeded(last_poll_at: i64, now: i64, threshold_secs: i64) -> bool {
    if last_poll_at >= now || threshold_secs < 0 {
        return false;
    }
    i128::from(now) - i128::from(last_poll_at) > i128::from(threshold_secs)
}

/// Summary of one `poll_once` iteration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PollReport {
    /// Number of updates returned by `getUpdates`.
    pub fetched: usize,
    /// Number of admitted updates newly inserted into the inbox.
    pub inserted: usize,
    /// Number of inbox rows dispatched successfully (marked `done`).
    pub dispatched: usize,
    /// Number of messages, callbacks, and stopped-generation updates rejected
    /// by ingress admission.
    pub rejected: usize,
    /// Number of admitted native draft-stop updates handed to the dialogue.
    pub stopped: usize,
    /// Number of unsupported update types ignored.
    pub unsupported: usize,
}

/// Errors returned by a polling iteration.
#[derive(Debug, Error)]
pub enum PollError {
    /// Telegram transport or API failure.
    #[error(transparent)]
    Telegram(#[from] TelegramError),
    /// SQLite persistence failure.
    #[error(transparent)]
    Store(#[from] ghost_link_store::StoreError),
}

/// Long-polling Telegram update processor backed by the SQLite inbox.
pub struct Poller {
    client: Arc<TelegramClient>,
    dialogue: Arc<Dialogue>,
    allowed_user_ids: Vec<u64>,
    next_offset: Option<i64>,
    poll_timeout_secs: u64,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
}

impl Poller {
    /// Creates a poller with no initial offset and the default poll timeout.
    pub fn new(
        client: Arc<TelegramClient>,
        dialogue: Arc<Dialogue>,
        allowed_user_ids: Vec<u64>,
    ) -> Self {
        Self {
            client,
            dialogue,
            allowed_user_ids,
            next_offset: None,
            poll_timeout_secs: DEFAULT_POLL_TIMEOUT_SECS,
            clock: Arc::new(system_unix_now),
        }
    }

    /// Overrides the poller clock (used by deterministic gap tests).
    #[cfg(test)]
    pub(crate) fn with_clock(mut self, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn record_poll_contact(&self, now: i64) -> Result<(), PollError> {
        let store = self.dialogue.store();
        let previous = { lock_store(store).get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)? };
        if let Some(previous) = previous
            && offline_gap_exceeded(previous, now, OFFLINE_GAP_REPORT_SECS)
        {
            let recipients = self.gap_recipient_chat_ids();
            if !recipients.is_empty() {
                let now_ms = unix_ms_now();
                let messages: Vec<NewOutboxMessage> = recipients
                    .iter()
                    .map(|chat_id| {
                        NewOutboxMessage::text(*chat_id, OFFLINE_GAP_NOTICE, now_ms)
                            .with_dedupe_key(format!("offline-gap:{previous}:{chat_id}"))
                    })
                    .collect();
                let results = { lock_store(store).enqueue_outbox_batch(&messages)? };
                self.dialogue.outbox_wake().notify();
                let inserted = results.iter().filter(|result| result.inserted).count();
                tracing::info!(
                    gap_secs = now.saturating_sub(previous),
                    recipients = recipients.len(),
                    inserted,
                    "offline gap over 24 hours detected; notice enqueued"
                );
            }
        }
        let next_last_poll_at = match previous {
            Some(previous) if previous > now => previous,
            _ => now,
        };
        lock_store(store).set_runtime_state(RUNTIME_STATE_LAST_POLL_AT, next_last_poll_at)?;
        Ok(())
    }

    fn gap_recipient_chat_ids(&self) -> Vec<i64> {
        let mut ids: Vec<i64> = self
            .allowed_user_ids
            .iter()
            .filter_map(|id| i64::try_from(*id).ok())
            .filter(|id| *id > 0)
            .collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Runs one long-polling iteration: fetch, admit, persist, then dispatch.
    ///
    /// The offset advanced during this iteration is only sent to Telegram on
    /// the next `get_updates` call inside a subsequent `poll_once`.
    ///
    /// # Errors
    ///
    /// Returns [`PollError::Telegram`] when `getUpdates` or a direct
    /// interactive Telegram send fails, and [`PollError::Store`] when an inbox
    /// or dialogue store operation fails. A store insert failure (or a
    /// callback handling store failure) does not advance the offset for that
    /// update, so Telegram can redeliver it; a pending action consumed before a
    /// later store error cannot be executed twice on redelivery. Informational
    /// replies are enqueued in the outbox and delivered/retried by its worker;
    /// a direct interactive send failure leaves the message row in
    /// `dispatching`.
    pub async fn poll_once(&mut self) -> Result<PollReport, PollError> {
        let updates = self
            .client
            .get_updates(self.next_offset, self.poll_timeout_secs, ALLOWED_UPDATES)
            .await?;
        let contact_now = self.now();
        self.record_poll_contact(contact_now)?;

        let mut report = PollReport {
            fetched: updates.len(),
            ..PollReport::default()
        };
        let mut to_dispatch = Vec::new();

        for update in updates {
            match update {
                Update::Unsupported { update_id } => {
                    tracing::debug!(update_id, "unsupported Telegram update ignored");
                    self.acknowledge(update_id);
                    report.unsupported += 1;
                }
                Update::Message(message) => {
                    let update_id = message.update_id;
                    match admit_update(&message, &self.allowed_user_ids) {
                        Admission::Rejected(reason) => {
                            tracing::debug!(reason = %reason, "Telegram update rejected by ingress");
                            self.acknowledge(update_id);
                            report.rejected += 1;
                        }
                        Admission::Accepted(accepted) => {
                            let entry = NewInboxEntry::from_accepted(&accepted, contact_now);
                            let inserted =
                                lock_store(self.dialogue.store()).insert_received(&entry)?;
                            self.acknowledge(update_id);
                            if inserted {
                                report.inserted += 1;
                                to_dispatch.push(accepted);
                            }
                        }
                    }
                }
                Update::CallbackQuery(query) => {
                    let update_id = query.update_id;
                    match admit_callback(&query, &self.allowed_user_ids) {
                        CallbackAdmission::Rejected(reason) => {
                            tracing::debug!(reason = %reason, "Telegram callback rejected by ingress");
                            self.acknowledge(update_id);
                            report.rejected += 1;
                        }
                        CallbackAdmission::Accepted(accepted) => {
                            match self.dialogue.handle_callback(&accepted).await {
                                Ok(()) => {
                                    self.acknowledge(update_id);
                                }
                                Err(RuntimeError::Store(error)) => {
                                    tracing::warn!(
                                        update_id,
                                        "callback handling failed; leaving offset unadvanced"
                                    );
                                    return Err(PollError::Store(error));
                                }
                                Err(RuntimeError::Telegram(error)) => {
                                    tracing::warn!(
                                        update_id,
                                        error = %error,
                                        "callback handling failed; leaving offset unadvanced"
                                    );
                                    return Err(PollError::Telegram(error));
                                }
                            }
                        }
                    }
                }
                Update::StoppedMessageGeneration(stopped) => {
                    let update_id = stopped.update_id;
                    match admit_stopped_generation(&stopped, &self.allowed_user_ids) {
                        StoppedGenerationAdmission::Rejected(reason) => {
                            tracing::debug!(
                                reason = %reason,
                                "Telegram stopped-generation update rejected by ingress"
                            );
                            self.acknowledge(update_id);
                            report.rejected += 1;
                        }
                        StoppedGenerationAdmission::Accepted(accepted) => {
                            match self
                                .dialogue
                                .handle_stopped_generation(accepted.chat_id(), accepted.draft_id())
                                .await
                            {
                                Ok(()) => {
                                    self.acknowledge(update_id);
                                    report.stopped += 1;
                                }
                                Err(RuntimeError::Store(error)) => {
                                    tracing::warn!(
                                        update_id,
                                        "stopped-generation handling failed; leaving offset unadvanced"
                                    );
                                    return Err(PollError::Store(error));
                                }
                                Err(RuntimeError::Telegram(error)) => {
                                    tracing::warn!(
                                        update_id,
                                        error = %error,
                                        "stopped-generation handling failed; leaving offset unadvanced"
                                    );
                                    return Err(PollError::Telegram(error));
                                }
                            }
                        }
                    }
                }
            }
        }

        for accepted in to_dispatch {
            let update_id = accepted.update_id();
            if !lock_store(self.dialogue.store()).mark_dispatching(update_id)? {
                continue;
            }

            match self.dialogue.handle_update(&accepted).await {
                Ok(()) => {
                    if lock_store(self.dialogue.store()).mark_done(update_id)? {
                        report.dispatched += 1;
                    } else {
                        tracing::warn!(
                            update_id,
                            "inbox row was not dispatching while marking done"
                        );
                    }
                }
                Err(RuntimeError::Telegram(error)) => {
                    tracing::warn!(
                        update_id,
                        chat_id = accepted.chat_id(),
                        error = %error,
                        "failed to send Telegram reply; leaving inbox row dispatching"
                    );
                    return Err(PollError::Telegram(error));
                }
                Err(RuntimeError::Store(error)) => return Err(PollError::Store(error)),
            }
        }

        Ok(report)
    }

    fn acknowledge(&mut self, update_id: i64) {
        let next = update_id.saturating_add(1);
        self.next_offset = Some(self.next_offset.map_or(next, |current| current.max(next)));
    }
}

fn system_unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use ghost_link_core::{ImageAttachment, ImageMime, MAX_IMAGE_ATTACHMENT_BYTES, RunStatus};
    use ghost_link_opencode::ServerEvent;
    use ghost_link_store::{
        InboxEntry, InboxStatus, NewInboxEntry, NewOutboxMessage, NewPendingAction,
        PENDING_ACTION_KIND_BUSY_CHOICE, PENDING_ACTION_KIND_STALE_MESSAGE,
        RUNTIME_STATE_LAST_POLL_AT, RunRecord, Store,
    };
    use serde_json::{Value, json};

    use super::*;
    use crate::dialogue::{
        BUSY_SESSION_REPLY, CALLBACK_FORM_SUBMITTED_REPLY, CALLBACK_INTERRUPT_FAILED_REPLY,
        CALLBACK_INTERRUPTING_REPLY, CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY, CALLBACK_QUEUED_REPLY,
        CALLBACK_STALE_CONFIRMED_REPLY, CALLBACK_STALE_DISCARDED_REPLY, CALLBACK_UNAVAILABLE_REPLY,
        CANCEL_FAILED_REPLY, CANCEL_NO_ACTIVE_REPLY, CANCEL_REQUESTED_REPLY, Dialogue,
        IMAGE_DOWNLOAD_FAILED_REPLY, IMAGE_PROMPT_FALLBACK_TEXT, IMAGE_TOO_LARGE_REPLY,
        ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY, PROMPT_FAILED_REPLY, RUN_ABORTED_NOTICE,
        STALE_MESSAGE_DELIVERY_FAILED_DISCARDED_NOTICE, STALE_MESSAGE_DISCARD_BUTTON_TEXT,
        STALE_MESSAGE_SEND_BUTTON_TEXT, START_REPLY, STOP_FAILED_NOTICE,
    };
    use crate::test_support::{
        LogCapture, MockOpencode, MockTelegram, TEST_TELEGRAM_TOKEN, TestClock, drain_outbox,
        success_messages_for_prompt, unix_now_secs, wait_for,
    };

    const OWNER_ID: u64 = 123_456_789;
    const OTHER_ALLOWED_ID: u64 = 987_654_321;
    const STRANGER_ID: u64 = 555_555_555;
    const CHAT_ID: i64 = 123_456_789;
    const OTHER_CHAT_ID: i64 = 987_654_321;
    const STRANGER_CHAT_ID: i64 = 555_555_555;
    const GROUP_CHAT_ID: i64 = -100_123_456;
    const MESSAGE_DATE: i64 = 1_767_000_000;
    const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";

    struct TestRig {
        telegram: MockTelegram,
        opencode: MockOpencode,
        store: Arc<Mutex<Store>>,
        dialogue: Arc<Dialogue>,
        poller: Poller,
    }

    impl TestRig {
        async fn new(allowed: Vec<u64>) -> Self {
            let clock = TestClock::new(unix_now_secs());
            Self::with_clock(allowed, clock).await
        }

        async fn with_clock(allowed: Vec<u64>, clock: TestClock) -> Self {
            let telegram = MockTelegram::start().await;
            let opencode = MockOpencode::start().await;
            let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
            let telegram_client = Arc::new(telegram.client());
            let opencode_client = Arc::new(opencode.client());
            let dialogue = Arc::new(
                Dialogue::new(
                    Arc::clone(&telegram_client),
                    opencode_client,
                    Arc::clone(&store),
                    BTreeMap::from([("ghostlink".to_owned(), PathBuf::from(PROJECT_DIR))]),
                    300,
                )
                .with_clock(clock.reader())
                .with_streaming_throttle(Duration::from_millis(10)),
            );
            let poller = Poller::new(telegram_client, Arc::clone(&dialogue), allowed)
                .with_clock(clock.reader());
            Self {
                telegram,
                opencode,
                store,
                dialogue,
                poller,
            }
        }

        fn row(&self, update_id: i64) -> InboxEntry {
            lock_store(&self.store)
                .get(update_id)
                .expect("get inbox row")
                .expect("inbox row exists")
        }

        fn rows(&self) -> Vec<InboxEntry> {
            lock_store(&self.store).list_all().expect("list inbox rows")
        }

        fn active_runs(&self) -> Vec<RunRecord> {
            lock_store(&self.store)
                .active_runs()
                .expect("list active runs")
        }

        async fn drain_outbox(&self) {
            drain_outbox(&self.dialogue).await;
        }

        async fn poll_once(&mut self) -> Result<PollReport, PollError> {
            let result = self.poller.poll_once().await;
            self.drain_outbox().await;
            result
        }

        fn get_updates_requests(&self) -> Vec<crate::test_support::MockRequest> {
            self.telegram
                .requests()
                .into_iter()
                .filter(|request| request.target == "/bottest-token/getUpdates")
                .collect()
        }

        fn session_id(&self) -> String {
            lock_store(&self.store)
                .get_session(CHAT_ID)
                .expect("get session")
                .expect("session exists")
        }

        fn busy_callback_data(&self) -> (String, String) {
            let keyboard = self
                .telegram
                .last_reply_markup()
                .expect("busy keyboard was sent");
            let rows = keyboard["inline_keyboard"]
                .as_array()
                .expect("inline keyboard rows");
            let queue = rows[0][0]["callback_data"]
                .as_str()
                .expect("queue callback data")
                .to_owned();
            let interrupt = rows[1][0]["callback_data"]
                .as_str()
                .expect("interrupt callback data")
                .to_owned();
            (queue, interrupt)
        }

        async fn start_active_run(&mut self, prompt: &str) -> (String, String) {
            let update = message_update(1, OWNER_ID, CHAT_ID, "private", Some(prompt));
            self.telegram.push_updates(json!([update]));
            let report = self.poller.poll_once().await.expect("start run poll");
            assert_eq!(report.inserted, 1);
            let session = self.session_id();
            let run = lock_store(&self.store)
                .active_run(&session)
                .expect("active run")
                .expect("run exists");
            (
                session,
                run.prompt_message_id.expect("first prompt message id"),
            )
        }

        async fn create_busy_choice(&mut self, update_id: i64, prompt: &str) -> (String, String) {
            let update = message_update(update_id, OWNER_ID, CHAT_ID, "private", Some(prompt));
            self.telegram.push_updates(json!([update]));
            let report = self.poller.poll_once().await.expect("busy poll");
            assert_eq!(report.fetched, 1);
            assert_eq!(report.inserted, 1);
            assert_eq!(report.dispatched, 1);
            self.busy_callback_data()
        }
    }

    fn callback_update(
        update_id: i64,
        callback_id: &str,
        from_id: u64,
        chat_id: i64,
        chat_type: &str,
        data: Option<&str>,
    ) -> Value {
        let mut callback = json!({
            "id": callback_id,
            "from": { "id": from_id, "is_bot": false, "first_name": "Test" },
            "message": {
                "message_id": 1,
                "chat": { "id": chat_id, "type": chat_type },
                "date": MESSAGE_DATE
            },
            "chat_instance": "instance"
        });
        if let Some(data) = data {
            callback["data"] = json!(data);
        }
        json!({ "update_id": update_id, "callback_query": callback })
    }

    fn execution_event(kind: &str, session_id: &str) -> ServerEvent {
        serde_json::from_value(json!({
            "id": "evt_poller_test",
            "type": kind,
            "data": { "sessionID": session_id }
        }))
        .expect("parse ServerEvent")
    }

    fn streaming_delta_event(event_id: &str, session_id: &str, delta: &str) -> ServerEvent {
        serde_json::from_value(json!({
            "id": event_id,
            "type": "session.text.delta",
            "data": {
                "sessionID": session_id,
                "assistantMessageID": "msg_poller_stream",
                "ordinal": 0,
                "delta": delta
            }
        }))
        .expect("parse streaming ServerEvent")
    }

    fn stopped_update(
        update_id: i64,
        chat_id: i64,
        chat_type: &str,
        draft_id: Option<i64>,
    ) -> Value {
        let mut stopped = json!({
            "chat": { "id": chat_id, "type": chat_type }
        });
        if let Some(draft_id) = draft_id {
            stopped["draft_id"] = json!(draft_id);
        }
        json!({
            "update_id": update_id,
            "stopped_message_generation": stopped
        })
    }

    fn message_update(
        update_id: i64,
        from_id: u64,
        chat_id: i64,
        chat_type: &str,
        text: Option<&str>,
    ) -> Value {
        message_update_dated(
            update_id,
            from_id,
            chat_id,
            chat_type,
            text,
            unix_now_secs(),
        )
    }

    fn message_update_dated(
        update_id: i64,
        from_id: u64,
        chat_id: i64,
        chat_type: &str,
        text: Option<&str>,
        message_date: i64,
    ) -> Value {
        let mut message = json!({
            "message_id": 1,
            "from": { "id": from_id, "is_bot": false, "first_name": "Test" },
            "chat": { "id": chat_id, "type": chat_type },
            "date": message_date,
        });
        if let Some(text) = text {
            message["text"] = json!(text);
        }
        json!({ "update_id": update_id, "message": message })
    }

    fn assert_no_token_in_requests(requests: &[crate::test_support::MockRequest]) {
        for request in requests {
            let rendered = String::from_utf8_lossy(&request.body);
            assert!(!rendered.contains(TEST_TELEGRAM_TOKEN), "{rendered}");
        }
    }

    #[tokio::test]
    async fn allowed_private_start_inserts_inbox_dispatches_and_confirms_offset_next_poll() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let before = unix_now_secs();
        let update = message_update(101, OWNER_ID, CHAT_ID, "private", Some("/start"));
        let after = unix_now_secs();
        rig.telegram.push_updates(json!([update]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(
            second,
            PollReport {
                fetched: 0,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );

        assert_eq!(rig.telegram.sent_texts(), vec![START_REPLY.to_owned()]);
        assert!(
            rig.opencode.requests().is_empty(),
            "static command must not call OpenCode"
        );
        let updates = rig.get_updates_requests();
        assert_eq!(updates.len(), 2);
        assert!(
            !updates[0]
                .json()
                .as_object()
                .expect("getUpdates JSON object")
                .contains_key("offset")
        );
        assert_eq!(updates[1].json()["offset"], json!(102));
        assert_eq!(
            updates[1].json()["timeout"],
            json!(DEFAULT_POLL_TIMEOUT_SECS)
        );
        assert_eq!(
            updates[1].json()["allowed_updates"],
            json!(["message", "callback_query", "stopped_message_generation"])
        );
        assert_no_token_in_requests(&rig.telegram.requests());

        let row = rig.row(101);
        assert_eq!(row.from_id, OWNER_ID);
        assert_eq!(row.chat_id, CHAT_ID);
        assert_eq!(row.text.as_deref(), Some("/start"));
        assert!(
            row.message_date >= before && row.message_date <= after,
            "expected fresh message date, got {}",
            row.message_date
        );
        assert_eq!(row.status, InboxStatus::Done);
        assert_eq!(rig.rows().len(), 1);
    }

    #[tokio::test]
    async fn stranger_private_start_is_silent_and_offset_advances() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(
            111,
            STRANGER_ID,
            STRANGER_CHAT_ID,
            "private",
            Some("/start"),
        );
        rig.telegram.push_updates(json!([update]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 1,
                stopped: 0,
                unsupported: 0,
            }
        );
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);

        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.rows().is_empty());
        let updates = rig.get_updates_requests();
        assert_eq!(updates.len(), 2);
        assert_eq!(updates[1].json()["offset"], json!(112));
    }

    #[tokio::test]
    async fn group_message_from_allowed_user_is_silent_and_offset_advances() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(121, OWNER_ID, GROUP_CHAT_ID, "group", Some("/start"));
        rig.telegram.push_updates(json!([update]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 1,
                stopped: 0,
                unsupported: 0,
            }
        );
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);

        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.rows().is_empty());
        let updates = rig.get_updates_requests();
        assert_eq!(updates[1].json()["offset"], json!(122));
    }

    #[tokio::test]
    async fn duplicate_update_redelivery_is_not_dispatched_twice() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(131, OWNER_ID, CHAT_ID, "private", Some("/start"));
        rig.telegram.push_updates(json!([update.clone()]));
        rig.telegram.push_updates(json!([update]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(
            second,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        let third = rig.poll_once().await.expect("third poll");
        assert_eq!(third.fetched, 0);

        assert_eq!(rig.telegram.sent_texts().len(), 1);
        assert!(rig.opencode.requests().is_empty());
        let updates = rig.get_updates_requests();
        assert_eq!(updates.len(), 3);
        assert_eq!(updates[1].json()["offset"], json!(132));
        assert_eq!(updates[2].json()["offset"], json!(132));

        let rows = rig.rows();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, InboxStatus::Done);
        assert_eq!(rows[0].update_id, 131);
    }

    #[tokio::test]
    async fn preexisting_inbox_row_is_not_dispatched_or_modified() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let original = NewInboxEntry {
            attachment: None,
            update_id: 141,
            from_id: OWNER_ID,
            chat_id: CHAT_ID,
            text: Some("original text".to_owned()),
            message_date: MESSAGE_DATE,
            received_at: 1_767_000_050,
        };
        assert!(
            lock_store(&rig.store)
                .insert_received(&original)
                .expect("preinsert")
        );
        let stored_before = rig.row(141);
        let update = message_update(141, OWNER_ID, CHAT_ID, "private", Some("/start"));
        rig.telegram.push_updates(json!([update]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);

        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(142));
        assert_eq!(rig.row(141), stored_before);
        assert_eq!(stored_before.status, InboxStatus::Received);
    }

    #[tokio::test]
    async fn callback_query_missing_sender_is_rejected_and_offset_advances() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        rig.telegram.push_updates(json!([
            {
                "update_id": 151,
                "callback_query": {
                    "id": "fake-callback",
                    "message": {
                        "message_id": 1,
                        "chat": { "id": CHAT_ID, "type": "private" }
                    },
                    "data": "q:0123456789abcdef0123456789abcdef"
                }
            }
        ]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 1,
                stopped: 0,
                unsupported: 0,
            }
        );
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);
        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.rows().is_empty());
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(152));
    }

    #[tokio::test]
    async fn unsupported_update_is_ignored_and_offset_advances() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        rig.telegram.push_updates(json!([
            { "update_id": 153, "edited_message": { "message_id": 1 } }
        ]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 0,
                unsupported: 1,
            }
        );
        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.rows().is_empty());
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(154));
    }

    #[tokio::test]
    async fn native_stop_update_interrupts_once_clears_queue_stops_drafts_and_advances_offset() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("slow native work").await;
        lock_store(&rig.store)
            .enqueue_prompt(&ghost_link_store::NewQueuedPrompt {
                chat_id: CHAT_ID,
                session_id: session_id.clone(),
                prompt_text: "queued to clear".to_owned(),
                prompt_message_id: "msg_queued_native_poller".to_owned(),
                priority: 0,
                created_at: MESSAGE_DATE,
                attachment: None,
            })
            .expect("enqueue queued prompt");

        rig.dialogue
            .handle_server_event(&streaming_delta_event(
                "evt_poller_stop_first",
                &session_id,
                "Working",
            ))
            .await
            .expect("delta handled");
        wait_for(Duration::from_secs(2), || {
            rig.telegram.sent_drafts().len() == 1
        })
        .await;
        let draft = rig.telegram.sent_drafts().remove(0);
        assert_eq!(draft["chat_id"], json!(CHAT_ID));
        assert_eq!(draft["draft_id"], json!(1));
        assert_eq!(draft["can_stop"], json!(true));
        assert_eq!(draft["keep_on_stop"], json!(true));

        rig.telegram
            .push_updates(json!([stopped_update(400, CHAT_ID, "private", Some(1))]));
        let report = rig.poll_once().await.expect("native stop poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 1,
                unsupported: 0,
            }
        );
        let interrupts = rig.opencode.interrupt_requests();
        assert_eq!(interrupts.len(), 1);
        assert_eq!(
            interrupts[0].target,
            format!("/api/session/{session_id}/interrupt?resume=false")
        );
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("queue count"),
            0
        );
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.active_runs()[0].id, 1);
        assert_eq!(rig.active_runs()[0].status, RunStatus::Running);
        assert!(
            rig.telegram.sent_texts().is_empty(),
            "native stop must not send a chat reply or callback answer"
        );
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert_eq!(rig.rows().len(), 1, "stopped update is not stored in inbox");

        // Further streaming events for the stopped run cannot send drafts.
        rig.dialogue
            .handle_server_event(&streaming_delta_event(
                "evt_poller_stop_after",
                &session_id,
                " after stop",
            ))
            .await
            .expect("late delta ignored");
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(rig.telegram.sent_drafts().len(), 1);

        // Duplicate/replayed stop is admitted but cannot interrupt again.
        rig.telegram
            .push_updates(json!([stopped_update(401, CHAT_ID, "private", Some(1))]));
        let duplicate = rig.poll_once().await.expect("duplicate stop poll");
        assert_eq!(
            duplicate,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 1,
                unsupported: 0,
            }
        );
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        assert_eq!(rig.telegram.sent_drafts().len(), 1);

        let probe = rig.poll_once().await.expect("offset probe");
        assert_eq!(probe.fetched, 0);
        assert_eq!(
            rig.get_updates_requests()
                .last()
                .expect("probe request")
                .json()["offset"],
            json!(402)
        );

        rig.dialogue
            .handle_server_event(&execution_event(
                "session.execution.interrupted",
                &session_id,
            ))
            .await
            .expect("interrupted event");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("get run")
                .expect("run exists")
                .status,
            RunStatus::Aborted
        );
        assert!(rig.active_runs().is_empty());
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![RUN_ABORTED_NOTICE.to_owned()]
        );
        assert_eq!(rig.telegram.sent_drafts().len(), 1);

        // A stop for an inactive/terminal run is admitted and ignored safely.
        rig.telegram
            .push_updates(json!([stopped_update(402, CHAT_ID, "private", Some(1))]));
        let inactive = rig.poll_once().await.expect("inactive stop poll");
        assert_eq!(inactive.fetched, 1);
        assert_eq!(inactive.stopped, 1);
        assert_eq!(inactive.rejected, 0);
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![RUN_ABORTED_NOTICE.to_owned()]
        );
    }

    #[tokio::test]
    async fn rejected_native_stop_updates_are_silent_and_advance_offset() {
        let mut rig = TestRig::new(vec![OWNER_ID, OTHER_ALLOWED_ID]).await;
        let (session_id, _) = rig.start_active_run("protected native work").await;
        let capture = LogCapture::start();

        rig.telegram.push_updates(json!([
            stopped_update(500, STRANGER_CHAT_ID, "private", Some(1)),
            stopped_update(501, GROUP_CHAT_ID, "group", Some(1)),
            stopped_update(502, CHAT_ID, "group", Some(1)),
            stopped_update(503, CHAT_ID, "private", None),
            stopped_update(504, CHAT_ID, "private", Some(0)),
            stopped_update(505, CHAT_ID, "private", Some(-1)),
            json!({ "update_id": 506, "stopped_message_generation": { "draft_id": 1 } }),
            stopped_update(507, 0, "private", Some(1)),
            stopped_update(508, CHAT_ID, "channel", Some(1)),
            json!({
                "update_id": 509,
                "stopped_message_generation": "SECRET_STOPPED_RAW_UPDATE"
            }),
        ]));
        let report = rig.poll_once().await.expect("rejected stop batch");
        assert_eq!(
            report,
            PollReport {
                fetched: 10,
                inserted: 0,
                dispatched: 0,
                rejected: 9,
                stopped: 0,
                unsupported: 1,
            }
        );
        assert!(rig.opencode.interrupt_requests().is_empty());
        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.telegram.sent_drafts().is_empty());
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert_eq!(rig.rows().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("queue count"),
            0
        );
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.active_runs()[0].id, 1);
        assert_eq!(rig.active_runs()[0].status, RunStatus::Running);

        let probe = rig.poll_once().await.expect("offset probe");
        assert_eq!(probe.fetched, 0);
        assert_eq!(
            rig.get_updates_requests()
                .last()
                .expect("probe request")
                .json()["offset"],
            json!(510)
        );

        // Another allowlisted chat and an unknown draft id cannot stop this run.
        rig.telegram.push_updates(json!([
            stopped_update(510, OTHER_CHAT_ID, "private", Some(1)),
            stopped_update(511, CHAT_ID, "private", Some(999)),
        ]));
        let accepted_but_ignored = rig.poll_once().await.expect("mismatched stop poll");
        assert_eq!(
            accepted_but_ignored,
            PollReport {
                fetched: 2,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 2,
                unsupported: 0,
            }
        );
        assert!(
            rig.opencode.interrupt_requests().is_empty(),
            "wrong chat or unknown draft must never interrupt"
        );
        assert!(rig.telegram.sent_texts().is_empty());
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.active_runs()[0].id, 1);
        assert_eq!(rig.active_runs()[0].status, RunStatus::Running);

        let logs = capture.contents();
        assert!(!logs.contains("SECRET_STOPPED_RAW_UPDATE"), "{logs}");
    }

    #[tokio::test]
    async fn native_stop_failure_notifies_once_and_preserves_run_and_queue() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, prompt_id) = rig.start_active_run("work failing stop").await;
        lock_store(&rig.store)
            .enqueue_prompt(&ghost_link_store::NewQueuedPrompt {
                chat_id: CHAT_ID,
                session_id: session_id.clone(),
                prompt_text: "queued after failed stop".to_owned(),
                prompt_message_id: "msg_queued_failed_stop".to_owned(),
                priority: 0,
                created_at: MESSAGE_DATE,
                attachment: None,
            })
            .expect("enqueue queued prompt");
        rig.dialogue
            .handle_server_event(&streaming_delta_event(
                "evt_poller_fail_first",
                &session_id,
                "Still running",
            ))
            .await
            .expect("delta handled");
        wait_for(Duration::from_secs(2), || {
            rig.telegram.sent_drafts().len() == 1
        })
        .await;
        rig.opencode.fail_interrupt(503);

        rig.telegram
            .push_updates(json!([stopped_update(600, CHAT_ID, "private", Some(1))]));
        let report = rig.poll_once().await.expect("failed stop poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 1,
                unsupported: 0,
            }
        );
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![STOP_FAILED_NOTICE.to_owned()]
        );
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.active_runs()[0].id, 1);
        assert_eq!(rig.active_runs()[0].status, RunStatus::Running);
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("queue count"),
            1
        );
        assert_eq!(rig.telegram.sent_drafts().len(), 1);

        rig.dialogue
            .handle_server_event(&streaming_delta_event(
                "evt_poller_fail_after",
                &session_id,
                " after failure",
            ))
            .await
            .expect("late delta ignored");
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(rig.telegram.sent_drafts().len(), 1);

        // Duplicate stop does not interrupt or notify again.
        rig.telegram
            .push_updates(json!([stopped_update(601, CHAT_ID, "private", Some(1))]));
        let duplicate = rig.poll_once().await.expect("duplicate failed stop");
        assert_eq!(duplicate.stopped, 1);
        assert_eq!(duplicate.rejected, 0);
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![STOP_FAILED_NOTICE.to_owned()]
        );
        let probe = rig.poll_once().await.expect("offset probe");
        assert_eq!(probe.fetched, 0);
        assert_eq!(
            rig.get_updates_requests()
                .last()
                .expect("probe request")
                .json()["offset"],
            json!(602)
        );

        // The failed stop leaves the run active; when it finishes normally the
        // preserved queue starts once without any automatic interrupt retry.
        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("success event");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("get run")
                .expect("run exists")
                .status,
            RunStatus::Done
        );
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[1].json()["id"], json!("msg_queued_failed_stop"));
        assert_eq!(prompts[1].json()["text"], json!("queued after failed stop"));
        let active = rig.active_runs();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].id, 2);
        assert_eq!(active[0].status, RunStatus::Running);
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
    }

    #[tokio::test]
    async fn plain_text_auto_creates_session_sends_one_prompt_and_marks_inbox_done() {
        const PROMPT: &str = "sensitive prompt body that must not be echoed";
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(161, OWNER_ID, CHAT_ID, "private", Some(PROMPT));
        rig.telegram.push_updates(json!([update]));

        let report = rig.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );

        assert!(
            rig.telegram.sent_texts().is_empty(),
            "a successful prompt must not send an immediate reply"
        );
        let create_requests = rig.opencode.session_create_requests();
        assert_eq!(create_requests.len(), 1);
        let create_body = create_requests[0].json();
        let session_id = create_body["id"].as_str().expect("session id").to_owned();
        assert!(session_id.starts_with("ses_"), "{session_id}");
        assert_eq!(
            session_id.len(),
            "ses_".len() + 32,
            "expected ses_<uuid simple>: {session_id}"
        );
        assert!(
            session_id["ses_".len()..]
                .chars()
                .all(|character| character.is_ascii_hexdigit()),
            "{session_id}"
        );
        assert_eq!(create_body["location"]["directory"], json!(PROJECT_DIR));
        assert_eq!(create_body["title"], json!("GhostLink"));

        let prompt_requests = rig.opencode.prompt_requests();
        assert_eq!(prompt_requests.len(), 1);
        assert_eq!(
            prompt_requests[0].target,
            format!("/api/session/{session_id}/prompt")
        );
        let prompt_body = prompt_requests[0].json();
        let prompt_id = prompt_body["id"].as_str().expect("prompt id").to_owned();
        assert!(prompt_id.starts_with("msg_"), "{prompt_id}");
        assert_eq!(prompt_id.len(), "msg_".len() + 32);
        assert_eq!(prompt_body["text"], json!(PROMPT));
        assert_eq!(prompt_body["delivery"], json!("queue"));
        assert_eq!(prompt_body["resume"], json!(true));

        assert_eq!(
            lock_store(&rig.store)
                .get_session(CHAT_ID)
                .expect("session"),
            Some(session_id.clone())
        );
        let active = rig.active_runs();
        assert_eq!(active.len(), 1);
        assert_eq!(active[0].chat_id, CHAT_ID);
        assert_eq!(active[0].session_id, session_id);
        assert_eq!(
            active[0].prompt_message_id.as_deref(),
            Some(prompt_id.as_str())
        );
        assert_eq!(active[0].status, RunStatus::Running);

        let row = rig.row(161);
        assert_eq!(row.status, InboxStatus::Done);
        assert_eq!(row.text.as_deref(), Some(PROMPT));
        assert_no_token_in_requests(&rig.telegram.requests());
    }

    #[tokio::test]
    async fn duplicate_telegram_update_redelivery_does_not_duplicate_prompt() {
        const PROMPT: &str = "hello once";
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(171, OWNER_ID, CHAT_ID, "private", Some(PROMPT));
        rig.telegram.push_updates(json!([update.clone()]));
        rig.telegram.push_updates(json!([update]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(first.inserted, 1);
        assert_eq!(first.dispatched, 1);
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 1);
        assert_eq!(second.inserted, 0);
        assert_eq!(second.dispatched, 0);
        let _ = rig.poll_once().await.expect("third poll");

        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.rows().len(), 1);
        assert_eq!(rig.row(171).status, InboxStatus::Done);
        assert!(rig.telegram.sent_texts().is_empty());
    }

    #[tokio::test]
    async fn batch_dispatches_newly_inserted_updates_in_order() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let first_update = message_update(181, OWNER_ID, CHAT_ID, "private", Some("/start"));
        let second_update = message_update(182, OWNER_ID, CHAT_ID, "private", Some("hello"));
        rig.telegram
            .push_updates(json!([first_update, second_update]));

        let report = rig.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 2,
                inserted: 2,
                dispatched: 2,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );

        assert_eq!(rig.telegram.sent_texts(), vec![START_REPLY.to_owned()]);
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].json()["text"], json!("hello"));
        let rows = rig.rows();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.status == InboxStatus::Done));
        assert_eq!(rows[0].update_id, 181);
        assert_eq!(rows[1].update_id, 182);
    }

    #[tokio::test]
    async fn reply_send_failure_is_handled_by_outbox_without_failing_poll() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(191, OWNER_ID, CHAT_ID, "private", Some("/start"));
        rig.telegram.push_updates(json!([update]));
        rig.telegram
            .fail_next_send(400, "Bad Request: chat not found");

        let report = rig
            .poll_once()
            .await
            .expect("outbox enqueue keeps poll green");
        assert_eq!(report.inserted, 1);
        assert_eq!(report.dispatched, 1);
        assert_eq!(rig.row(191).status, InboxStatus::Done);
        let items = lock_store(&rig.store).list_outbox().expect("outbox");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].status, ghost_link_store::OutboxStatus::Failed);
        assert_eq!(items[0].payload, None);
        assert_eq!(items[0].fallback_payload, None);
        assert_eq!(items[0].last_error_kind.as_deref(), Some("api_bad_request"));
        assert!(!format!("{:?}", items[0]).contains(START_REPLY));
        assert!(!format!("{:?}", items[0]).contains(TEST_TELEGRAM_TOKEN));

        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);
        assert!(rig.opencode.requests().is_empty());
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(192));
    }

    #[tokio::test]
    async fn prompt_failure_marks_run_failed_replies_and_never_retries() {
        const PROMPT: &str = "please fail once";
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        rig.opencode.fail_prompt(500);
        let update = message_update(201, OWNER_ID, CHAT_ID, "private", Some(PROMPT));
        rig.telegram.push_updates(json!([update.clone()]));
        rig.telegram.push_updates(json!([update]));

        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![PROMPT_FAILED_REPLY.to_owned()]
        );
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert!(rig.active_runs().is_empty());
        let failed_run = lock_store(&rig.store)
            .get_run(1)
            .expect("get run")
            .expect("run exists");
        assert_eq!(failed_run.status, RunStatus::Failed);

        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 1);
        assert_eq!(second.inserted, 0);
        assert_eq!(second.dispatched, 0);
        assert_eq!(
            rig.opencode.prompt_requests().len(),
            1,
            "prompt must never be retried automatically"
        );
        assert_eq!(rig.telegram.sent_texts().len(), 1);
    }

    #[tokio::test]
    async fn busy_prompt_sends_buttons_and_stores_pending_action_without_second_run() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let first = message_update(211, OWNER_ID, CHAT_ID, "private", Some("first prompt"));
        let second = message_update(212, OWNER_ID, CHAT_ID, "private", Some("second prompt"));
        rig.telegram.push_updates(json!([first, second]));

        let report = rig.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 2,
                inserted: 2,
                dispatched: 2,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 1);
        assert_eq!(prompts[0].json()["text"], json!("first prompt"));
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![BUSY_SESSION_REPLY.to_owned()]
        );
        let sent = rig.telegram.sent_messages();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["chat_id"], json!(CHAT_ID));
        let keyboard = sent[0]["reply_markup"]["inline_keyboard"]
            .as_array()
            .expect("inline keyboard");
        assert_eq!(keyboard.len(), 2);
        assert_eq!(keyboard[0][0]["text"], json!("Queue"));
        assert_eq!(keyboard[1][0]["text"], json!("Interrupt and send"));
        let queue = keyboard[0][0]["callback_data"]
            .as_str()
            .expect("queue data");
        let interrupt = keyboard[1][0]["callback_data"]
            .as_str()
            .expect("interrupt data");
        assert!(queue.starts_with("q:"), "{queue}");
        assert!(interrupt.starts_with("x:"), "{interrupt}");
        assert!(queue.len() <= 64 && interrupt.len() <= 64);
        let key = queue.strip_prefix("q:").expect("queue key");
        assert_eq!(interrupt.strip_prefix("x:"), Some(key));
        assert_eq!(key.len(), 32);

        let session_id = rig.session_id();
        let pending = lock_store(&rig.store)
            .get_pending_action(key)
            .expect("get pending")
            .expect("pending stored");
        assert_eq!(pending.kind, PENDING_ACTION_KIND_BUSY_CHOICE);
        assert_eq!(pending.chat_id, CHAT_ID);
        assert_eq!(pending.from_id, OWNER_ID);
        assert_eq!(pending.session_id.as_deref(), Some(session_id.as_str()));
        assert_eq!(pending.prompt_text, "second prompt");
        assert_eq!(pending.consumed_at, None);
        assert_eq!(pending.expires_at - pending.created_at, 300);

        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert_eq!(rig.rows().len(), 2);
        assert!(rig.rows().iter().all(|row| row.status == InboxStatus::Done));
    }

    #[tokio::test]
    async fn queue_callback_enqueues_and_starts_once_after_success_without_double_click() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, first_prompt_id) = rig.start_active_run("first prompt").await;
        let (queue_data, _) = rig.create_busy_choice(301, "second prompt").await;
        let key = queue_data.strip_prefix("q:").expect("key").to_owned();

        let callback = callback_update(
            302,
            "cb-queue",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([callback]));
        let report = rig.poll_once().await.expect("callback poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        assert_eq!(
            rig.telegram.answer_callback_requests(),
            vec![json!({ "callback_query_id": "cb-queue", "text": CALLBACK_QUEUED_REPLY })]
        );
        let queued = lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queued list");
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].prompt_text, "second prompt");
        assert_eq!(queued[0].priority, 0);
        assert_eq!(queued[0].chat_id, CHAT_ID);
        assert!(queued[0].prompt_message_id.starts_with("msg_"));
        assert_eq!(queued[0].prompt_message_id.len(), "msg_".len() + 32);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.rows().len(), 2, "callbacks are not inserted into inbox");
        let pending = lock_store(&rig.store)
            .get_pending_action(&key)
            .expect("get pending")
            .expect("pending row");
        assert!(pending.consumed_at.is_some());

        // Double click / duplicate delivery cannot enqueue or start twice.
        let duplicate = callback_update(
            303,
            "cb-queue-dup",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([duplicate]));
        let duplicate_report = rig.poll_once().await.expect("duplicate poll");
        assert_eq!(duplicate_report.fetched, 1);
        assert_eq!(duplicate_report.inserted, 0);
        assert_eq!(
            rig.telegram.answer_callback_requests()[1],
            json!({ "callback_query_id": "cb-queue-dup", "text": CALLBACK_UNAVAILABLE_REPLY })
        );
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            1
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);

        // Completing the active run delivers its answer and starts the queued prompt once.
        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("success event");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("get")
                .expect("run")
                .status,
            RunStatus::Done
        );
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[1].json()["id"], json!(queued[0].prompt_message_id));
        assert_eq!(prompts[1].json()["text"], json!("second prompt"));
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
            active[0].prompt_message_id.as_deref(),
            Some(queued[0].prompt_message_id.as_str())
        );
        assert_eq!(active[0].status, RunStatus::Running);
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![
                BUSY_SESSION_REPLY.to_owned(),
                "MOCK_TEXT: hello from mock".to_owned()
            ]
        );

        // Completing the second run does not replay or start anything else.
        rig.opencode.set_messages(
            &session_id,
            success_messages_for_prompt(&queued[0].prompt_message_id),
        );
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("second success");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(2)
                .expect("get")
                .expect("run")
                .status,
            RunStatus::Done
        );
        assert!(rig.active_runs().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 2);

        // Next poll sends the offset advanced through all three callback updates.
        let next = rig.poll_once().await.expect("next poll");
        assert_eq!(next.fetched, 0);
        assert_eq!(
            rig.get_updates_requests().last().expect("poll").json()["offset"],
            json!(304)
        );
    }

    #[tokio::test]
    async fn duplicate_callback_update_redelivery_cannot_execute_twice() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let (queue_data, _) = rig.create_busy_choice(501, "queued once").await;
        let callback = callback_update(
            502,
            "cb-redelivered",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([callback.clone()]));
        rig.poll_once().await.expect("first callback delivery");
        rig.telegram.push_updates(json!([callback]));
        rig.poll_once().await.expect("redelivered callback");
        let answers = rig.telegram.answer_callback_requests();
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0]["text"], json!(CALLBACK_QUEUED_REPLY));
        assert_eq!(answers[1]["text"], json!(CALLBACK_UNAVAILABLE_REPLY));
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            1
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(
            rig.rows().len(),
            2,
            "callback update is not stored in inbox"
        );
    }

    #[tokio::test]
    async fn interrupt_and_send_callback_interrupts_then_starts_queued_after_interrupted_event() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("slow first").await;
        let (_, interrupt_data) = rig.create_busy_choice(311, "urgent second").await;

        let callback = callback_update(
            312,
            "cb-interrupt",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&interrupt_data),
        );
        rig.telegram.push_updates(json!([callback]));
        let report = rig
            .poller
            .poll_once()
            .await
            .expect("interrupt callback poll");
        assert_eq!(report.fetched, 1);
        assert_eq!(report.rejected, 0);
        let interrupts = rig.opencode.interrupt_requests();
        assert_eq!(interrupts.len(), 1);
        assert_eq!(
            interrupts[0].target,
            format!("/api/session/{session_id}/interrupt?resume=false")
        );
        assert_eq!(
            rig.telegram.answer_callback_requests(),
            vec![
                json!({ "callback_query_id": "cb-interrupt", "text": CALLBACK_INTERRUPTING_REPLY })
            ]
        );
        let queued = lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queue");
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].priority, 1);
        assert_eq!(queued[0].prompt_text, "urgent second");
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Running
        );

        // Double click cannot interrupt or enqueue twice.
        let duplicate = callback_update(
            313,
            "cb-interrupt-dup",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&interrupt_data),
        );
        rig.telegram.push_updates(json!([duplicate]));
        rig.poll_once().await.expect("duplicate interrupt poll");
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
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Aborted
        );
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[1].json()["id"], json!(queued[0].prompt_message_id));
        assert_eq!(prompts[1].json()["text"], json!("urgent second"));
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
        assert!(
            rig.telegram
                .sent_texts()
                .contains(&RUN_ABORTED_NOTICE.to_owned())
        );

        // No automatic replay of either prompt after the queued prompt completes.
        rig.opencode.set_messages(
            &session_id,
            success_messages_for_prompt(&queued[0].prompt_message_id),
        );
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("second success");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(2)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Done
        );
        assert!(rig.active_runs().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 2);
        rig.dialogue.reconcile().await.expect("idle reconcile");
        rig.drain_outbox().await;
        assert_eq!(rig.opencode.prompt_requests().len(), 2);
    }

    #[tokio::test]
    async fn interrupt_api_failure_answers_queued_and_waits_for_active_run_to_finish() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, first_prompt_id) = rig.start_active_run("slow first").await;
        let (_, interrupt_data) = rig.create_busy_choice(321, "queued after failure").await;
        rig.opencode.fail_interrupt(500);

        let callback = callback_update(
            322,
            "cb-interrupt-fail",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&interrupt_data),
        );
        rig.telegram.push_updates(json!([callback]));
        rig.poll_once().await.expect("interrupt failure callback");
        assert_eq!(
            rig.telegram.answer_callback_requests()[0]["text"],
            json!(CALLBACK_INTERRUPT_FAILED_REPLY)
        );
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            1
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.active_runs()[0].id, 1);

        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("old run success");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Done
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 2);
        assert_eq!(
            rig.opencode.prompt_requests()[1].json()["text"],
            json!("queued after failure")
        );
        assert!(
            rig.active_runs()
                .iter()
                .any(|run| run.id == 2 && run.status == RunStatus::Running)
        );
    }

    #[tokio::test]
    async fn interrupt_and_send_without_active_run_starts_prompt_without_interrupt_call() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let (_, interrupt_data) = rig.create_busy_choice(331, "race prompt").await;
        assert!(
            lock_store(&rig.store)
                .transition_run(1, RunStatus::Done, MESSAGE_DATE + 1)
                .expect("finish active run in store")
        );
        let callback = callback_update(
            332,
            "cb-race",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&interrupt_data),
        );
        rig.telegram.push_updates(json!([callback]));
        rig.poll_once().await.expect("race callback poll");
        assert!(rig.opencode.interrupt_requests().is_empty());
        assert_eq!(
            rig.telegram.answer_callback_requests()[0]["text"],
            json!(crate::dialogue::CALLBACK_INTERRUPT_IDLE_REPLY)
        );
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[1].json()["text"], json!("race prompt"));
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.active_runs()[0].id, 2);
    }

    #[tokio::test]
    async fn rejected_callbacks_are_silent_and_do_not_consume_pending_action() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let (queue_data, _) = rig.create_busy_choice(350, "safe prompt").await;
        let key = queue_data.strip_prefix("q:").expect("key");

        let missing_message = json!({
            "update_id": 353,
            "callback_query": {
                "id": "cb-no-message",
                "from": { "id": OWNER_ID },
                "data": queue_data
            }
        });
        let missing_id = json!({
            "update_id": 356,
            "callback_query": {
                "from": { "id": OWNER_ID },
                "message": {
                    "message_id": 1,
                    "chat": { "id": CHAT_ID, "type": "private" }
                },
                "data": queue_data
            }
        });
        rig.telegram.push_updates(json!([
            callback_update(
                351,
                "cb-stranger",
                STRANGER_ID,
                STRANGER_CHAT_ID,
                "private",
                Some(&queue_data)
            ),
            callback_update(
                352,
                "cb-group",
                OWNER_ID,
                GROUP_CHAT_ID,
                "group",
                Some(&queue_data)
            ),
            missing_message,
            callback_update(
                354,
                "cb-malformed",
                OWNER_ID,
                CHAT_ID,
                "private",
                Some("q:bad")
            ),
            callback_update(355, "cb-no-data", OWNER_ID, CHAT_ID, "private", None),
            missing_id,
        ]));

        let report = rig
            .poller
            .poll_once()
            .await
            .expect("rejected callback batch");
        assert_eq!(
            report,
            PollReport {
                fetched: 6,
                inserted: 0,
                dispatched: 0,
                rejected: 5,
                stopped: 0,
                unsupported: 1,
            }
        );
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(key)
                .expect("get")
                .expect("row")
                .consumed_at,
            None,
            "rejected callbacks must not consume the pending action"
        );
        let offset_probe = rig.poll_once().await.expect("offset probe");
        assert_eq!(offset_probe.fetched, 0);
        assert_eq!(
            rig.get_updates_requests().last().expect("probe").json()["offset"],
            json!(357)
        );

        // The owner can still use the untouched action afterwards.
        let valid = callback_update(
            357,
            "cb-valid",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([valid]));
        rig.poll_once().await.expect("valid callback");
        assert_eq!(
            rig.telegram.answer_callback_requests()[0]["text"],
            json!(CALLBACK_QUEUED_REPLY)
        );
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            1
        );
    }

    #[tokio::test]
    async fn wrong_allowlisted_user_cannot_consume_then_owner_can_queue() {
        let mut rig = TestRig::new(vec![OWNER_ID, OTHER_ALLOWED_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let (queue_data, _) = rig.create_busy_choice(351, "owner prompt").await;
        let key = queue_data.strip_prefix("q:").expect("key");

        let wrong_user = callback_update(
            352,
            "cb-wrong-user",
            OTHER_ALLOWED_ID,
            OTHER_CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([wrong_user]));
        let report = rig.poll_once().await.expect("wrong user poll");
        assert_eq!(report.rejected, 0);
        assert_eq!(
            rig.telegram.answer_callback_requests(),
            vec![
                json!({ "callback_query_id": "cb-wrong-user", "text": CALLBACK_UNAVAILABLE_REPLY })
            ]
        );
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(key)
                .expect("get")
                .expect("row")
                .consumed_at,
            None
        );

        let owner = callback_update(
            353,
            "cb-owner",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([owner]));
        rig.poll_once().await.expect("owner callback");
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
    }

    #[tokio::test]
    async fn expired_and_unknown_callbacks_answer_generic_without_execution() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let expired_key = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        lock_store(&rig.store)
            .create_pending_action(&NewPendingAction {
                attachment: None,
                key: expired_key.to_owned(),
                kind: PENDING_ACTION_KIND_BUSY_CHOICE.to_owned(),
                chat_id: CHAT_ID,
                from_id: OWNER_ID,
                session_id: Some(session_id.clone()),
                prompt_text: "expired prompt".to_owned(),
                message_id: None,
                permission: None,
                form_id: None,
                created_at: 1,
                expires_at: 1,
            })
            .expect("expired pending");
        let expired_data = format!("q:{expired_key}");
        let unknown_data = "q:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

        rig.telegram.push_updates(json!([
            callback_update(
                360,
                "cb-expired",
                OWNER_ID,
                CHAT_ID,
                "private",
                Some(&expired_data)
            ),
            callback_update(
                361,
                "cb-unknown",
                OWNER_ID,
                CHAT_ID,
                "private",
                Some(unknown_data)
            ),
        ]));
        let report = rig
            .poller
            .poll_once()
            .await
            .expect("expired callback batch");
        assert_eq!(report.fetched, 2);
        assert_eq!(report.rejected, 0);
        let answers = rig.telegram.answer_callback_requests();
        assert_eq!(answers.len(), 2);
        assert_eq!(answers[0]["text"], json!(CALLBACK_UNAVAILABLE_REPLY));
        assert_eq!(answers[1]["text"], json!(CALLBACK_UNAVAILABLE_REPLY));
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(expired_key)
                .expect("get")
                .expect("row")
                .consumed_at,
            None
        );
        let offset_probe = rig.poll_once().await.expect("offset probe");
        assert_eq!(offset_probe.fetched, 0);
        assert_eq!(
            rig.get_updates_requests().last().expect("probe").json()["offset"],
            json!(362)
        );
    }

    #[tokio::test]
    async fn callback_answer_failure_does_not_fail_poll_or_revert_queued_prompt() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let (queue_data, _) = rig
            .create_busy_choice(371, "queued despite answer failure")
            .await;
        rig.telegram
            .fail_next_answer_callback(500, "temporary Telegram failure");
        let callback = callback_update(
            372,
            "cb-answer-fail",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([callback]));

        let report = rig
            .poller
            .poll_once()
            .await
            .expect("poll must survive answer failure");
        assert_eq!(report.fetched, 1);
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            1
        );
        assert_eq!(rig.telegram.answer_callback_requests().len(), 1);
        let next = rig.poll_once().await.expect("next poll");
        assert_eq!(next.fetched, 0);
        assert_eq!(
            rig.get_updates_requests().last().expect("poll").json()["offset"],
            json!(373)
        );
    }

    #[tokio::test]
    async fn cancel_command_with_active_run_interrupts_clears_queue_and_replies() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("long work").await;
        let (queue_data, _) = rig.create_busy_choice(381, "queued message").await;
        let queue_callback = callback_update(
            382,
            "cb-queue-cancel",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([queue_callback]));
        rig.poll_once().await.expect("queue callback");
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            1
        );

        let cancel = message_update(383, OWNER_ID, CHAT_ID, "private", Some("/cancel"));
        rig.telegram.push_updates(json!([cancel]));
        rig.poll_once().await.expect("cancel poll");
        let interrupts = rig.opencode.interrupt_requests();
        assert_eq!(interrupts.len(), 1);
        assert_eq!(
            interrupts[0].target,
            format!("/api/session/{session_id}/interrupt?resume=false")
        );
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert!(
            rig.telegram
                .sent_texts()
                .contains(&CANCEL_REQUESTED_REPLY.to_owned())
        );
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Running,
            "run is only aborted when OpenCode confirms interruption"
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);

        rig.dialogue
            .handle_server_event(&execution_event(
                "session.execution.interrupted",
                &session_id,
            ))
            .await
            .expect("interrupted event");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Aborted
        );
        assert!(
            rig.telegram
                .sent_texts()
                .contains(&RUN_ABORTED_NOTICE.to_owned())
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
    }

    #[tokio::test]
    async fn cancel_without_active_run_and_stop_alias_do_not_call_backend() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        lock_store(&rig.store)
            .set_session(CHAT_ID, "ses_idle")
            .expect("set idle session");
        rig.telegram.push_updates(json!([
            message_update(390, OWNER_ID, CHAT_ID, "private", Some("/cancel")),
            message_update(391, OWNER_ID, CHAT_ID, "private", Some("/stop")),
        ]));
        let report = rig.poll_once().await.expect("cancel no-op poll");
        assert_eq!(report.inserted, 2);
        assert_eq!(report.dispatched, 2);
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![
                CANCEL_NO_ACTIVE_REPLY.to_owned(),
                CANCEL_NO_ACTIVE_REPLY.to_owned()
            ]
        );
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.rows().iter().all(|row| row.status == InboxStatus::Done));
    }

    #[tokio::test]
    async fn stop_alias_interrupt_failure_leaves_run_and_queue_unchanged() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("long work").await;
        let (queue_data, _) = rig.create_busy_choice(401, "keep queued").await;
        let queue_callback = callback_update(
            402,
            "cb-keep",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([queue_callback]));
        rig.poll_once().await.expect("queue callback");
        rig.opencode.fail_interrupt(503);

        let stop = message_update(403, OWNER_ID, CHAT_ID, "private", Some("/stop"));
        rig.telegram.push_updates(json!([stop]));
        rig.poll_once().await.expect("stop poll");
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        assert!(
            rig.telegram
                .sent_texts()
                .contains(&CANCEL_FAILED_REPLY.to_owned())
        );
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            1
        );
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Running
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
    }

    #[tokio::test]
    async fn busy_buttons_send_failure_leaves_inbox_dispatching_and_no_second_prompt() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let busy = message_update(411, OWNER_ID, CHAT_ID, "private", Some("busy prompt"));
        rig.telegram.push_updates(json!([busy]));
        rig.telegram
            .fail_next_send(400, "Bad Request: chat not found");

        let error = rig
            .poller
            .poll_once()
            .await
            .expect_err("busy button send must fail");
        assert!(matches!(error, PollError::Telegram(_)));
        assert!(!format!("{error}").contains(TEST_TELEGRAM_TOKEN));
        assert_eq!(rig.row(411).status, InboxStatus::Dispatching);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert_eq!(rig.active_runs().len(), 1);
    }

    #[tokio::test]
    async fn reconcile_starts_queued_prompt_once_after_finalizing_active_run() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, first_prompt_id) = rig.start_active_run("first").await;
        let (queue_data, _) = rig.create_busy_choice(421, "queued after reconcile").await;
        let callback = callback_update(
            422,
            "cb-reconcile-queue",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([callback]));
        rig.poll_once().await.expect("queue callback");
        let queued = lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queue list");
        assert_eq!(queued.len(), 1);
        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
        rig.opencode.set_active_sessions(&[]);

        rig.dialogue
            .reconcile()
            .await
            .expect("reconcile finalizes old run");
        rig.drain_outbox().await;
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run")
                .expect("row")
                .status,
            RunStatus::Done
        );
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 2);
        assert_eq!(prompts[1].json()["id"], json!(queued[0].prompt_message_id));
        assert_eq!(prompts[1].json()["text"], json!("queued after reconcile"));
        assert_eq!(
            lock_store(&rig.store)
                .queued_prompt_count(&session_id)
                .expect("count"),
            0
        );
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.active_runs()[0].id, 2);

        // A second reconcile while the new run is active in the backend changes nothing.
        rig.opencode.set_active_sessions(&[session_id.as_str()]);
        rig.dialogue.reconcile().await.expect("second reconcile");
        rig.drain_outbox().await;
        assert_eq!(rig.opencode.prompt_requests().len(), 2);
        assert_eq!(rig.active_runs().len(), 1);
    }

    #[tokio::test]
    async fn rejected_and_unsupported_counts_add_up_in_batch() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let stranger = message_update(
            221,
            STRANGER_ID,
            STRANGER_CHAT_ID,
            "private",
            Some("/start"),
        );
        let group = message_update(222, OWNER_ID, GROUP_CHAT_ID, "group", Some("/start"));
        let unsupported = json!({ "update_id": 223, "edited_message": {} });
        rig.telegram
            .push_updates(json!([stranger, group, unsupported]));

        let report = rig.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 3,
                inserted: 0,
                dispatched: 0,
                rejected: 2,
                stopped: 0,
                unsupported: 1,
            }
        );
        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.opencode.requests().is_empty());
        let second = rig.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(224));
    }
    #[tokio::test]
    async fn permission_callbacks_via_poller_allow_once_and_drop_strangers_and_groups_silently() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let event: ServerEvent = serde_json::from_value(json!({
            "id": "evt_perm_poller",
            "type": "permission.asked",
            "data": {
                "id": "per_poller_1",
                "sessionID": session_id,
                "action": "shell",
                "resources": ["printf 'poller-permission\n'"],
                "save": ["printf *"]
            }
        }))
        .expect("parse permission event");
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("permission asked");
        let keyboard = rig
            .telegram
            .last_reply_markup()
            .expect("permission keyboard");
        let once_data = keyboard["inline_keyboard"]
            .as_array()
            .expect("rows")
            .iter()
            .flat_map(|row| row.as_array().expect("row"))
            .find(|button| button["text"] == json!("Once"))
            .expect("Once button")["callback_data"]
            .as_str()
            .expect("callback data")
            .to_owned();
        let key = once_data.strip_prefix("po:").expect("po prefix").to_owned();

        // Stranger and group callbacks are rejected silently and do not consume.
        rig.telegram.push_updates(json!([callback_update(
            400,
            "cb-perm-stranger",
            STRANGER_ID,
            STRANGER_CHAT_ID,
            "private",
            Some(&once_data),
        )]));
        let rejected_stranger = rig.poll_once().await.expect("stranger poll");
        assert_eq!(rejected_stranger.rejected, 1);
        rig.telegram.push_updates(json!([callback_update(
            401,
            "cb-perm-group",
            OWNER_ID,
            GROUP_CHAT_ID,
            "group",
            Some(&once_data),
        )]));
        let rejected_group = rig.poll_once().await.expect("group poll");
        assert_eq!(rejected_group.rejected, 1);
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert!(rig.opencode.permission_reply_requests().is_empty());
        assert!(rig.telegram.edit_markup_requests().is_empty());
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(&key)
                .expect("get")
                .expect("pending")
                .consumed_at,
            None
        );

        rig.telegram.push_updates(json!([callback_update(
            402,
            "cb-perm-owner",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&once_data),
        )]));
        let accepted = rig.poll_once().await.expect("owner poll");
        assert_eq!(accepted.rejected, 0);
        let replies = rig.opencode.permission_reply_requests();
        assert_eq!(replies.len(), 1);
        assert_eq!(
            replies[0].path(),
            format!("/api/session/{session_id}/permission/per_poller_1/reply")
        );
        assert_eq!(replies[0].json(), json!({ "decision": "once" }));
        assert_eq!(
            rig.telegram.answer_callback_requests()[0]["text"],
            json!(CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY)
        );
        assert_eq!(rig.telegram.edit_markup_requests().len(), 1);
        assert!(
            lock_store(&rig.store)
                .get_pending_action(&key)
                .expect("get")
                .expect("pending")
                .consumed_at
                .is_some()
        );
        rig.poll_once().await.expect("offset poll");
        assert_eq!(
            rig.get_updates_requests()
                .last()
                .expect("getUpdates")
                .json()["offset"],
            json!(403)
        );
    }

    #[tokio::test]
    async fn form_option_callbacks_via_poller_answer_once_and_drop_strangers_and_groups_silently() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, _) = rig.start_active_run("first").await;
        let event: ServerEvent = serde_json::from_value(json!({
            "id": "evt_form_poller",
            "type": "form.created",
            "data": {
                "form": {
                    "id": "frm_poller_1",
                    "sessionID": session_id,
                    "title": "Poller form",
                    "fields": [{
                        "key": "q0",
                        "title": "Pick",
                        "type": "string",
                        "options": [
                            { "value": "Alpha", "label": "Alpha" },
                            { "value": "Beta", "label": "Beta" }
                        ],
                        "custom": false
                    }]
                }
            }
        }))
        .expect("parse form event");
        rig.dialogue
            .handle_server_event(&event)
            .await
            .expect("form created");
        let keyboard = rig.telegram.last_reply_markup().expect("form keyboard");
        let option_data = keyboard["inline_keyboard"]
            .as_array()
            .expect("rows")
            .iter()
            .flat_map(|row| row.as_array().expect("row"))
            .find(|button| button["text"] == json!("Alpha"))
            .expect("Alpha button")["callback_data"]
            .as_str()
            .expect("callback data")
            .to_owned();
        let cancel_data = keyboard["inline_keyboard"]
            .as_array()
            .expect("rows")
            .iter()
            .flat_map(|row| row.as_array().expect("row"))
            .find(|button| button["text"] == json!("Cancel"))
            .expect("Cancel button")["callback_data"]
            .as_str()
            .expect("callback data")
            .to_owned();
        let key = cancel_data
            .strip_prefix("fc:")
            .expect("fc prefix")
            .to_owned();

        rig.telegram.push_updates(json!([callback_update(
            500,
            "cb-form-stranger",
            STRANGER_ID,
            STRANGER_CHAT_ID,
            "private",
            Some(&option_data),
        )]));
        let rejected_stranger = rig.poll_once().await.expect("stranger poll");
        assert_eq!(rejected_stranger.rejected, 1);
        rig.telegram.push_updates(json!([callback_update(
            501,
            "cb-form-group",
            OWNER_ID,
            GROUP_CHAT_ID,
            "group",
            Some(&option_data),
        )]));
        let rejected_group = rig.poll_once().await.expect("group poll");
        assert_eq!(rejected_group.rejected, 1);
        assert!(rig.telegram.answer_callback_requests().is_empty());
        assert!(rig.opencode.form_reply_requests().is_empty());
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(&key)
                .expect("get")
                .expect("pending")
                .consumed_at,
            None
        );

        rig.telegram.push_updates(json!([callback_update(
            502,
            "cb-form-owner",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&option_data),
        )]));
        let accepted = rig.poll_once().await.expect("owner poll");
        assert_eq!(accepted.rejected, 0);
        let replies = rig.opencode.form_reply_requests();
        assert_eq!(replies.len(), 1);
        assert_eq!(
            replies[0].path(),
            format!("/api/session/{session_id}/form/frm_poller_1/reply")
        );
        assert_eq!(replies[0].json(), json!({ "answer": { "q0": "Alpha" } }));
        assert_eq!(
            rig.telegram.answer_callback_requests()[0]["text"],
            json!(CALLBACK_FORM_SUBMITTED_REPLY)
        );
        assert!(
            lock_store(&rig.store)
                .get_pending_action(&key)
                .expect("get")
                .expect("pending")
                .consumed_at
                .is_some()
        );
        rig.poll_once().await.expect("offset poll");
        assert_eq!(
            rig.get_updates_requests()
                .last()
                .expect("getUpdates")
                .json()["offset"],
            json!(503)
        );
    }

    fn keyboard_button_data(keyboard: &Value, label: &str) -> String {
        keyboard["inline_keyboard"]
            .as_array()
            .expect("inline keyboard rows")
            .iter()
            .flat_map(|row| row.as_array().expect("row"))
            .find(|button| button["text"] == json!(label))
            .unwrap_or_else(|| panic!("button {label:?} not found in {keyboard}"))["callback_data"]
            .as_str()
            .expect("callback data")
            .to_owned()
    }

    #[tokio::test]
    async fn stale_message_via_poller_confirms_and_discards_once_without_duplicates() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID], clock.clone()).await;
        let stale_date = unix_now_secs() - 1_000;
        let stale_update = message_update_dated(
            600,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("stale prompt via poller"),
            stale_date,
        );
        rig.telegram.push_updates(json!([stale_update.clone()]));
        rig.telegram.push_updates(json!([stale_update]));

        let first = rig.poll_once().await.expect("stale poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
                stopped: 0,
                unsupported: 0,
            }
        );
        assert!(rig.opencode.requests().is_empty());
        assert!(
            lock_store(&rig.store)
                .get_session(CHAT_ID)
                .expect("session lookup")
                .is_none()
        );
        assert_eq!(rig.row(600).status, InboxStatus::Done);
        let keyboards = rig.telegram.keyboard_messages();
        assert_eq!(keyboards.len(), 1);
        assert_eq!(keyboards[0]["chat_id"], json!(CHAT_ID));
        let confirm_data = keyboard_button_data(
            &keyboards[0]["reply_markup"],
            STALE_MESSAGE_SEND_BUTTON_TEXT,
        );
        let discard_data = keyboard_button_data(
            &keyboards[0]["reply_markup"],
            STALE_MESSAGE_DISCARD_BUTTON_TEXT,
        );
        assert!(confirm_data.starts_with("sa:"));
        assert!(discard_data.starts_with("sd:"));
        let key = confirm_data.strip_prefix("sa:").expect("sa key").to_owned();
        assert_eq!(discard_data.strip_prefix("sd:"), Some(key.as_str()));
        let pending = lock_store(&rig.store)
            .get_pending_action(&key)
            .expect("pending")
            .expect("stale action stored");
        assert_eq!(pending.kind, PENDING_ACTION_KIND_STALE_MESSAGE);
        assert_eq!(pending.prompt_text, "stale prompt via poller");
        assert_eq!(pending.chat_id, CHAT_ID);
        assert_eq!(pending.from_id, OWNER_ID);
        assert_eq!(pending.session_id, None);
        assert_eq!(pending.expires_at - pending.created_at, 300);

        // Duplicate update redelivery is ignored by unique update_id.
        let second = rig.poll_once().await.expect("duplicate stale poll");
        assert_eq!(second.fetched, 1);
        assert_eq!(second.inserted, 0);
        assert_eq!(second.dispatched, 0);
        assert_eq!(rig.telegram.keyboard_messages().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .list_unconsumed_stale_message_actions()
                .expect("stale actions")
                .len(),
            1
        );

        // Owner confirms via poller: original prompt executes exactly once.
        let confirm = callback_update(
            601,
            "cb-stale-confirm",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&confirm_data),
        );
        rig.telegram.push_updates(json!([confirm]));
        let report = rig.poll_once().await.expect("confirm callback poll");
        assert_eq!(report.fetched, 1);
        assert_eq!(report.inserted, 0);
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_STALE_CONFIRMED_REPLY)
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(
            rig.opencode.prompt_requests()[0].json()["text"],
            json!("stale prompt via poller")
        );
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(&key)
                .expect("pending")
                .expect("row")
                .consumed_at,
            Some(base)
        );
        assert_eq!(rig.rows().len(), 1, "callbacks never enter inbox");

        // Replayed callback cannot execute the stored prompt twice.
        let replay = callback_update(
            602,
            "cb-stale-confirm-replay",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&confirm_data),
        );
        rig.telegram.push_updates(json!([replay]));
        rig.poll_once().await.expect("replay callback poll");
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );

        // A separate stale message can be discarded without execution.
        let discard_update = message_update_dated(
            603,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("discard me"),
            unix_now_secs() - 1_000,
        );
        rig.telegram.push_updates(json!([discard_update]));
        rig.poll_once().await.expect("second stale poll");
        let second_keyboard = rig
            .telegram
            .keyboard_messages()
            .into_iter()
            .last()
            .expect("second keyboard");
        let second_key = keyboard_button_data(
            &second_keyboard["reply_markup"],
            STALE_MESSAGE_SEND_BUTTON_TEXT,
        )
        .strip_prefix("sa:")
        .expect("sa key")
        .to_owned();
        let discard_data = keyboard_button_data(
            &second_keyboard["reply_markup"],
            STALE_MESSAGE_DISCARD_BUTTON_TEXT,
        );
        let discard = callback_update(
            604,
            "cb-stale-discard",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&discard_data),
        );
        rig.telegram.push_updates(json!([discard]));
        rig.poll_once().await.expect("discard callback poll");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_STALE_DISCARDED_REPLY)
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert!(
            lock_store(&rig.store)
                .get_pending_action(&second_key)
                .expect("pending")
                .expect("row")
                .consumed_at
                .is_some()
        );
        assert_eq!(
            lock_store(&rig.store)
                .list_unconsumed_stale_message_actions()
                .expect("stale actions")
                .len(),
            0
        );
        assert_eq!(rig.rows().len(), 2);
        assert!(rig.rows().iter().all(|row| row.status == InboxStatus::Done));
    }

    #[tokio::test]
    async fn stale_callbacks_via_poller_reject_stranger_group_wrong_user_kind_and_expiry() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID, OTHER_ALLOWED_ID], clock.clone()).await;
        let stale_update = message_update_dated(
            610,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("/new"),
            unix_now_secs() - 1_000,
        );
        rig.telegram.push_updates(json!([stale_update]));
        rig.poll_once().await.expect("stale command poll");
        let keyboard = rig.telegram.last_reply_markup().expect("stale keyboard");
        let confirm_data = keyboard_button_data(&keyboard, STALE_MESSAGE_SEND_BUTTON_TEXT);
        let key = confirm_data.strip_prefix("sa:").expect("sa key").to_owned();
        assert!(rig.opencode.requests().is_empty());

        // Stranger and group callbacks are rejected silently without consuming.
        rig.telegram.push_updates(json!([callback_update(
            611,
            "cb-stale-stranger",
            STRANGER_ID,
            STRANGER_CHAT_ID,
            "private",
            Some(&confirm_data),
        )]));
        assert_eq!(rig.poll_once().await.expect("stranger poll").rejected, 1);
        rig.telegram.push_updates(json!([callback_update(
            612,
            "cb-stale-group",
            OWNER_ID,
            GROUP_CHAT_ID,
            "group",
            Some(&confirm_data),
        )]));
        assert_eq!(rig.poll_once().await.expect("group poll").rejected, 1);
        assert!(rig.telegram.answer_callback_requests().is_empty());

        // Wrong allowlisted user gets unavailable without consuming.
        rig.telegram.push_updates(json!([callback_update(
            613,
            "cb-stale-wrong-user",
            OTHER_ALLOWED_ID,
            OTHER_CHAT_ID,
            "private",
            Some(&confirm_data),
        )]));
        rig.poll_once().await.expect("wrong user poll");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );

        // Wrong prefix (busy action) cannot consume the stale action.
        let wrong_kind_data = format!("q:{key}");
        rig.telegram.push_updates(json!([callback_update(
            614,
            "cb-stale-wrong-kind",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&wrong_kind_data),
        )]));
        rig.poll_once().await.expect("wrong kind poll");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(&key)
                .expect("pending")
                .expect("row")
                .consumed_at,
            None
        );

        // Expired stale action is rejected and never executes or consumes lazily.
        let expired_key = "dddddddddddddddddddddddddddddddd";
        lock_store(&rig.store)
            .create_pending_action(&NewPendingAction {
                attachment: None,
                key: expired_key.to_owned(),
                kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
                chat_id: CHAT_ID,
                from_id: OWNER_ID,
                session_id: None,
                prompt_text: "expired stale prompt".to_owned(),
                message_id: Some(999),
                permission: None,
                form_id: None,
                created_at: 1,
                expires_at: 1,
            })
            .expect("expired stale action");
        let expired_data = format!("sa:{expired_key}");
        rig.telegram.push_updates(json!([callback_update(
            615,
            "cb-stale-expired",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&expired_data),
        )]));
        rig.poll_once().await.expect("expired poll");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(expired_key)
                .expect("pending")
                .expect("row")
                .consumed_at,
            None
        );
        assert!(rig.opencode.requests().is_empty());

        // Owner confirm executes /new once; replay is unavailable.
        rig.telegram.push_updates(json!([callback_update(
            616,
            "cb-stale-owner",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&confirm_data),
        )]));
        rig.poll_once().await.expect("owner confirm poll");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_STALE_CONFIRMED_REPLY)
        );
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(&key)
                .expect("pending")
                .expect("row")
                .consumed_at,
            Some(base)
        );
        rig.telegram.push_updates(json!([callback_update(
            617,
            "cb-stale-owner-replay",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&confirm_data),
        )]));
        rig.poll_once().await.expect("owner replay poll");
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );
        assert_eq!(rig.rows().len(), 1);
    }

    #[tokio::test]
    async fn stale_confirmation_keyboard_send_failure_via_poller_is_fail_closed() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID], clock).await;
        let stale_update = message_update_dated(
            620,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("stale with failing keyboard"),
            unix_now_secs() - 1_000,
        );
        rig.telegram.push_updates(json!([stale_update]));
        rig.telegram
            .fail_next_send(400, "Bad Request: chat not found");
        let report = rig.poll_once().await.expect("fail-closed stale poll");
        assert_eq!(report.inserted, 1);
        assert_eq!(report.dispatched, 1);
        assert_eq!(rig.row(620).status, InboxStatus::Done);
        assert!(rig.opencode.requests().is_empty());
        assert_eq!(
            lock_store(&rig.store)
                .list_unconsumed_stale_message_actions()
                .expect("stale actions")
                .len(),
            0
        );
        let successful = rig.telegram.successful_sent_messages();
        assert!(
            successful
                .iter()
                .all(|message| message.get("reply_markup").is_none())
        );
        assert!(successful.iter().any(|message| {
            message["text"].as_str() == Some(STALE_MESSAGE_DELIVERY_FAILED_DISCARDED_NOTICE)
        }));
    }

    #[tokio::test]
    async fn poll_contact_tracks_first_start_short_gap_failed_poll_and_updates_after_success() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID], clock.clone()).await;
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("initial runtime state"),
            None
        );
        rig.poll_once().await.expect("first poll");
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base)
        );
        assert!(rig.telegram.sent_texts().is_empty());

        // Exactly 24 hours is not a gap (strictly greater is required).
        clock.advance(OFFLINE_GAP_REPORT_SECS);
        rig.poll_once().await.expect("boundary poll");
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base + OFFLINE_GAP_REPORT_SECS)
        );
        assert!(rig.telegram.sent_texts().is_empty());

        // A failed getUpdates poll does not update last_poll_at or report.
        clock.advance(10);
        rig.telegram
            .fail_next_get_updates(500, "temporary Telegram failure");
        let error = rig.poller.poll_once().await.expect_err("failed poll");
        assert!(matches!(error, PollError::Telegram(_)));
        assert!(!format!("{error}").contains(TEST_TELEGRAM_TOKEN));
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base + OFFLINE_GAP_REPORT_SECS)
        );
        rig.drain_outbox().await;
        assert!(rig.telegram.sent_texts().is_empty());

        // The next successful poll records contact.
        rig.poll_once().await.expect("success after failure");
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base + OFFLINE_GAP_REPORT_SECS + 10)
        );
        assert!(rig.telegram.sent_texts().is_empty());

        // A failed poll after a >24h silence neither updates nor reports.
        clock.advance(OFFLINE_GAP_REPORT_SECS + 5);
        rig.telegram.fail_next_get_updates(502, "bad gateway");
        rig.poller
            .poll_once()
            .await
            .expect_err("failed poll after silence");
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base + OFFLINE_GAP_REPORT_SECS + 10)
        );
        rig.drain_outbox().await;
        assert!(rig.telegram.sent_texts().is_empty());
    }

    #[tokio::test]
    async fn offline_gap_over_24h_reports_once_to_allowed_private_chats_via_outbox() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID, OTHER_ALLOWED_ID], clock.clone()).await;
        rig.poll_once().await.expect("first poll");
        assert!(rig.telegram.sent_texts().is_empty());

        clock.advance(OFFLINE_GAP_REPORT_SECS + 1);
        rig.poll_once().await.expect("gap poll");
        let texts = rig.telegram.sent_texts();
        assert_eq!(texts.len(), 2, "{texts:?}");
        assert!(texts.iter().all(|text| text == OFFLINE_GAP_NOTICE));
        assert!(!OFFLINE_GAP_NOTICE.contains(&OWNER_ID.to_string()));
        assert!(!OFFLINE_GAP_NOTICE.contains(&OTHER_ALLOWED_ID.to_string()));
        assert!(!OFFLINE_GAP_NOTICE.contains("private message"));
        assert!(OFFLINE_GAP_NOTICE.contains("24 hours"));
        assert!(OFFLINE_GAP_NOTICE.contains("dropped"));
        let mut chats: Vec<i64> = rig
            .telegram
            .sent_messages()
            .iter()
            .filter_map(|message| message["chat_id"].as_i64())
            .collect();
        chats.sort_unstable();
        assert_eq!(chats, vec![CHAT_ID, OTHER_CHAT_ID]);
        assert!(!chats.contains(&STRANGER_CHAT_ID));
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base + OFFLINE_GAP_REPORT_SECS + 1)
        );

        // Subsequent polls and a poller restart do not repeat the notice.
        rig.poll_once().await.expect("next poll");
        clock.advance(100);
        rig.poll_once().await.expect("another poll");
        assert_eq!(rig.telegram.sent_texts().len(), 2);
        let mut restarted = Poller::new(
            Arc::new(rig.telegram.client()),
            Arc::clone(&rig.dialogue),
            vec![OWNER_ID, OTHER_ALLOWED_ID],
        )
        .with_clock(clock.reader());
        restarted.poll_once().await.expect("restarted poll");
        rig.drain_outbox().await;
        assert_eq!(rig.telegram.sent_texts().len(), 2);

        // A new gap incident reports once again with distinct dedupe keys.
        clock.advance(OFFLINE_GAP_REPORT_SECS + 1);
        restarted.poll_once().await.expect("second gap poll");
        rig.drain_outbox().await;
        let texts = rig.telegram.sent_texts();
        assert_eq!(texts.len(), 4, "{texts:?}");
        assert!(texts.iter().all(|text| text == OFFLINE_GAP_NOTICE));
        let outbox = lock_store(&rig.store).list_outbox().expect("outbox");
        assert_eq!(outbox.len(), 4);
        assert!(outbox.iter().all(|item| {
            item.status == ghost_link_store::OutboxStatus::Done && item.payload.is_none()
        }));
    }

    #[tokio::test]
    async fn offline_gap_report_dedupes_when_last_poll_update_was_missed() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID], clock).await;
        let previous = base - OFFLINE_GAP_REPORT_SECS - 100;
        lock_store(&rig.store)
            .set_runtime_state(RUNTIME_STATE_LAST_POLL_AT, previous)
            .expect("seed last poll");
        // Simulate a crash after the notice was enqueued but before
        // last_poll_at was updated: the retry uses the same dedupe key.
        let pre_enqueued =
            NewOutboxMessage::text(CHAT_ID, OFFLINE_GAP_NOTICE, crate::outbox::unix_ms_now())
                .with_dedupe_key(format!("offline-gap:{previous}:{CHAT_ID}"));
        assert!(
            lock_store(&rig.store)
                .enqueue_outbox(&pre_enqueued)
                .expect("pre enqueue")
                .inserted
        );

        rig.poll_once().await.expect("gap retry poll");
        assert_eq!(
            lock_store(&rig.store).list_outbox().expect("outbox").len(),
            1
        );
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![OFFLINE_GAP_NOTICE.to_owned()]
        );
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base)
        );
        rig.poll_once().await.expect("next poll");
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![OFFLINE_GAP_NOTICE.to_owned()]
        );
    }

    #[tokio::test]
    async fn offline_gap_handles_clock_skew_future_timestamps_and_extreme_gaps() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID], clock.clone()).await;
        let future = base + 100_000;
        lock_store(&rig.store)
            .set_runtime_state(RUNTIME_STATE_LAST_POLL_AT, future)
            .expect("seed future poll");
        rig.poll_once().await.expect("future clock poll");
        assert!(rig.telegram.sent_texts().is_empty());
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(future),
            "future timestamp is not regressed"
        );

        clock.set(base - 1_000);
        rig.poll_once().await.expect("backwards clock poll");
        assert!(rig.telegram.sent_texts().is_empty());
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(future)
        );

        clock.set(base);
        lock_store(&rig.store)
            .set_runtime_state(RUNTIME_STATE_LAST_POLL_AT, i64::MIN)
            .expect("seed extreme old poll");
        rig.poll_once().await.expect("extreme gap poll");
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![OFFLINE_GAP_NOTICE.to_owned()]
        );
        assert_eq!(
            lock_store(&rig.store)
                .get_runtime_state(RUNTIME_STATE_LAST_POLL_AT)
                .expect("state"),
            Some(base)
        );

        assert_eq!(OFFLINE_GAP_REPORT_SECS, 86_400);
        assert!(!offline_gap_exceeded(
            base,
            base + OFFLINE_GAP_REPORT_SECS,
            OFFLINE_GAP_REPORT_SECS
        ));
        assert!(offline_gap_exceeded(
            base,
            base + OFFLINE_GAP_REPORT_SECS + 1,
            OFFLINE_GAP_REPORT_SECS
        ));
        assert!(!offline_gap_exceeded(
            base + 10,
            base,
            OFFLINE_GAP_REPORT_SECS
        ));
        assert!(!offline_gap_exceeded(base, base, -1));
        assert!(offline_gap_exceeded(
            i64::MIN,
            i64::MAX,
            OFFLINE_GAP_REPORT_SECS
        ));
    }

    #[tokio::test]
    async fn stale_message_after_long_gap_is_confirmed_while_gap_notice_goes_through_outbox() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID], clock.clone()).await;
        rig.poll_once().await.expect("initial poll");
        clock.advance(OFFLINE_GAP_REPORT_SECS + 1);
        let stale = message_update_dated(
            700,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("/new"),
            unix_now_secs() - 1_000,
        );
        rig.telegram.push_updates(json!([stale]));
        let report = rig.poll_once().await.expect("poll after gap");
        assert_eq!(report.inserted, 1);
        assert_eq!(report.dispatched, 1);
        assert!(rig.opencode.requests().is_empty());
        assert!(
            lock_store(&rig.store)
                .get_session(CHAT_ID)
                .expect("session lookup")
                .is_none()
        );
        assert_eq!(rig.row(700).status, InboxStatus::Done);
        assert!(
            rig.telegram
                .sent_texts()
                .iter()
                .any(|text| text == OFFLINE_GAP_NOTICE)
        );
        let keyboard = rig
            .telegram
            .last_reply_markup()
            .expect("stale confirmation keyboard");
        assert_eq!(rig.telegram.keyboard_messages().len(), 1);
        let confirm_data = keyboard_button_data(&keyboard, STALE_MESSAGE_SEND_BUTTON_TEXT);
        let key = confirm_data.strip_prefix("sa:").expect("sa key");
        assert_eq!(
            lock_store(&rig.store)
                .get_pending_action(key)
                .expect("pending")
                .expect("stale action")
                .kind,
            PENDING_ACTION_KIND_STALE_MESSAGE
        );

        let confirm = callback_update(
            701,
            "cb-post-gap-stale",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&confirm_data),
        );
        rig.telegram.push_updates(json!([confirm]));
        rig.poll_once().await.expect("post-gap confirm poll");
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert!(
            lock_store(&rig.store)
                .get_session(CHAT_ID)
                .expect("session lookup")
                .is_some()
        );
    }

    #[tokio::test]
    async fn offline_gap_report_logs_counts_without_recipient_ids_or_notice_content() {
        let capture = LogCapture::start();
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID, OTHER_ALLOWED_ID], clock.clone()).await;
        rig.poll_once().await.expect("first poll");
        clock.advance(OFFLINE_GAP_REPORT_SECS + 1);
        rig.poll_once().await.expect("gap poll");
        let logs = capture.contents();
        let gap_lines: Vec<&str> = logs
            .lines()
            .filter(|line| line.contains("offline gap over 24 hours"))
            .collect();
        assert!(!gap_lines.is_empty(), "{logs}");
        for line in gap_lines {
            assert!(line.contains("recipients=2"), "{line}");
            assert!(!line.contains(&OWNER_ID.to_string()), "{line}");
            assert!(!line.contains(&OTHER_ALLOWED_ID.to_string()), "{line}");
        }
        assert!(!logs.contains(OFFLINE_GAP_NOTICE), "{logs}");
    }

    fn image_bytes_for(mime: ImageMime) -> Vec<u8> {
        match mime {
            ImageMime::Jpeg => vec![0xFF, 0xD8, 0xFF, 0xE0, 1, 2, 3, 4],
            ImageMime::Png => vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3],
            ImageMime::WebP => {
                let mut bytes = b"RIFF\x20\x00\x00\x00WEBP".to_vec();
                bytes.extend_from_slice(&[1, 2, 3, 4]);
                bytes
            }
        }
    }

    fn image_message_update(
        update_id: i64,
        from_id: u64,
        chat_id: i64,
        chat_type: &str,
        caption: Option<&str>,
        extra: Value,
        message_date: i64,
    ) -> Value {
        let mut message = json!({
            "message_id": 1,
            "from": { "id": from_id, "is_bot": false, "first_name": "Test" },
            "chat": { "id": chat_id, "type": chat_type },
            "date": message_date,
        });
        if let Some(caption) = caption {
            message["caption"] = json!(caption);
        }
        if let Some(extra) = extra.as_object() {
            for (key, value) in extra {
                message[key] = value.clone();
            }
        }
        json!({ "update_id": update_id, "message": message })
    }

    fn photo_payload(file_id: &str, width: u64, height: u64, file_size: Option<u64>) -> Value {
        let mut photo = json!({
            "file_id": file_id,
            "width": width,
            "height": height,
        });
        if let Some(file_size) = file_size {
            photo["file_size"] = json!(file_size);
        }
        json!({ "photo": [photo] })
    }

    fn document_payload(
        file_id: &str,
        mime_type: &str,
        file_size: Option<u64>,
        file_name: Option<&str>,
    ) -> Value {
        let mut document = json!({
            "file_id": file_id,
            "mime_type": mime_type,
        });
        if let Some(file_size) = file_size {
            document["file_size"] = json!(file_size);
        }
        if let Some(file_name) = file_name {
            document["file_name"] = json!(file_name);
        }
        json!({ "document": document })
    }

    fn keyboard_callback_data(keyboard: &Value, label: &str) -> String {
        keyboard["inline_keyboard"]
            .as_array()
            .expect("inline keyboard rows")
            .iter()
            .flat_map(|row| row.as_array().expect("inline keyboard row"))
            .find(|button| button["text"].as_str() == Some(label))
            .unwrap_or_else(|| panic!("button {label:?} not found in {keyboard}"))["callback_data"]
            .as_str()
            .expect("callback data")
            .to_owned()
    }

    fn assert_prompt_files(
        request: &crate::test_support::MockRequest,
        text: &str,
        mime: ImageMime,
        bytes: &[u8],
    ) {
        let body = request.json();
        assert_eq!(body["text"], json!(text));
        assert_eq!(body["delivery"], json!("queue"));
        assert_eq!(body["resume"], json!(true));
        assert_eq!(
            body["files"],
            json!([{
                "uri": format!("data:{};base64,{}", mime.as_str(), STANDARD.encode(bytes)),
                "name": format!("image.{}", mime.extension()),
            }])
        );
    }

    #[tokio::test]
    async fn owner_photo_end_to_end_downloads_validates_posts_files_and_redacts_logs() {
        let capture = LogCapture::start();
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let bytes = image_bytes_for(ImageMime::Jpeg);
        let file_id = "SECRET_POLL_FILE_ID";
        let caption = "/new SECRET_POLL_CAPTION describe this photo";
        rig.telegram
            .set_image_file(file_id, "photos/secret_poll_photo.jpg", bytes.clone());
        let update = image_message_update(
            101,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(caption),
            photo_payload(file_id, 800, 600, Some(bytes.len() as u64)),
            unix_now_secs(),
        );
        rig.telegram.push_updates(json!([update]));

        let report = rig.poll_once().await.expect("photo poll");
        assert_eq!(report.fetched, 1);
        assert_eq!(report.inserted, 1);
        assert_eq!(report.dispatched, 1);
        assert_eq!(report.rejected, 0);

        let row = rig.row(101);
        assert_eq!(row.status, InboxStatus::Done);
        assert_eq!(row.text.as_deref(), Some(caption));
        assert_eq!(
            row.attachment,
            Some(ImageAttachment {
                file_id: file_id.to_owned(),
                mime: ImageMime::Jpeg,
                file_size: Some(bytes.len() as u64),
                file_name: None,
            })
        );
        let get_file = rig.telegram.get_file_requests();
        assert_eq!(get_file.len(), 1);
        assert_eq!(get_file[0].json(), json!({ "file_id": file_id }));
        let downloads = rig.telegram.file_download_requests();
        assert_eq!(downloads.len(), 1);
        assert_eq!(
            downloads[0].target,
            "/file/bottest-token/photos/secret_poll_photo.jpg"
        );
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 1);
        assert_prompt_files(&prompts[0], caption, ImageMime::Jpeg, &bytes);
        let session_id = rig.session_id();
        assert_eq!(
            prompts[0].target,
            format!("/api/session/{session_id}/prompt")
        );
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(rig.opencode.session_create_requests().len(), 1);
        assert!(
            rig.telegram.sent_texts().is_empty(),
            "slash caption must not run as a command"
        );
        assert_no_token_in_requests(&rig.opencode.requests());

        let logs = capture.contents();
        assert!(
            logs.contains("image attachment downloaded and validated"),
            "{logs}"
        );
        assert!(logs.contains("image prompt accepted by OpenCode"), "{logs}");
        let encoded = STANDARD.encode(&bytes);
        for secret in [
            file_id,
            caption,
            "secret_poll_photo.jpg",
            encoded.as_str(),
            "data:image/",
            TEST_TELEGRAM_TOKEN,
        ] {
            assert!(!logs.contains(secret), "log leaked {secret}: {logs}");
        }
    }

    #[tokio::test]
    async fn owner_image_documents_png_webp_jpeg_end_to_end() {
        let cases = [
            (
                ImageMime::Png,
                "image/png",
                Some("describe png"),
                "image.png",
                "SECRET_DOC.png",
            ),
            (
                ImageMime::WebP,
                "image/webp",
                None,
                "image.webp",
                "photo.webp",
            ),
            (
                ImageMime::Jpeg,
                "image/jpeg",
                Some("describe jpeg"),
                "image.jpg",
                "photo.jpg",
            ),
        ];
        for (index, (mime, mime_text, caption, expected_name, original_name)) in
            cases.into_iter().enumerate()
        {
            let mut rig = TestRig::new(vec![OWNER_ID]).await;
            let bytes = image_bytes_for(mime);
            let file_id = format!("doc-file-{index}");
            let path = format!("documents/secret_doc_{index}.bin");
            rig.telegram.set_image_file(&file_id, &path, bytes.clone());
            let update = image_message_update(
                110 + index as i64,
                OWNER_ID,
                CHAT_ID,
                "private",
                caption,
                document_payload(
                    &file_id,
                    mime_text,
                    Some(bytes.len() as u64),
                    Some(original_name),
                ),
                unix_now_secs(),
            );
            rig.telegram.push_updates(json!([update]));
            let report = rig.poll_once().await.expect("document poll");
            assert_eq!(report.inserted, 1);
            assert_eq!(report.dispatched, 1);
            assert_eq!(rig.telegram.get_file_requests().len(), 1);
            assert_eq!(rig.telegram.file_download_requests().len(), 1);
            let row = rig.row(110 + index as i64);
            assert_eq!(row.status, InboxStatus::Done);
            let attachment = row.attachment.expect("attachment metadata");
            assert_eq!(attachment.mime, mime);
            assert_eq!(attachment.file_size, Some(bytes.len() as u64));
            assert_eq!(attachment.file_name.as_deref(), Some(original_name));
            let prompts = rig.opencode.prompt_requests();
            assert_eq!(prompts.len(), 1);
            let expected_text = caption.unwrap_or(IMAGE_PROMPT_FALLBACK_TEXT);
            assert_prompt_files(&prompts[0], expected_text, mime, &bytes);
            assert_eq!(prompts[0].json()["files"][0]["name"], json!(expected_name));
        }
    }

    #[tokio::test]
    async fn stranger_and_group_image_updates_are_silent_and_never_download() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let stranger = image_message_update(
            120,
            STRANGER_ID,
            STRANGER_CHAT_ID,
            "private",
            Some("SECRET_STRANGER_CAPTION"),
            photo_payload("stranger-file-id", 100, 100, Some(10)),
            unix_now_secs(),
        );
        let group = image_message_update(
            121,
            OWNER_ID,
            GROUP_CHAT_ID,
            "group",
            Some("SECRET_GROUP_CAPTION"),
            document_payload("group-file-id", "image/png", Some(10), Some("private.png")),
            unix_now_secs(),
        );
        rig.telegram.push_updates(json!([stranger, group]));
        let report = rig.poll_once().await.expect("rejected poll");
        assert_eq!(report.fetched, 2);
        assert_eq!(report.rejected, 2);
        assert_eq!(report.inserted, 0);
        assert_eq!(report.dispatched, 0);
        assert!(rig.rows().is_empty());
        assert!(rig.telegram.get_file_requests().is_empty());
        assert!(rig.telegram.file_download_requests().is_empty());
        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.telegram.keyboard_messages().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.active_runs().is_empty());
    }

    #[tokio::test]
    async fn oversized_and_unsupported_media_via_poller_refuse_without_download() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let oversized = image_message_update(
            130,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("too large"),
            photo_payload(
                "oversized-file-id",
                800,
                600,
                Some(MAX_IMAGE_ATTACHMENT_BYTES + 1),
            ),
            unix_now_secs(),
        );
        let pdf = image_message_update(
            131,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("pdf caption"),
            document_payload(
                "pdf-file-id",
                "application/pdf",
                Some(100),
                Some("file.pdf"),
            ),
            unix_now_secs(),
        );
        let sticker = image_message_update(
            132,
            OWNER_ID,
            CHAT_ID,
            "private",
            None,
            json!({ "sticker": { "file_id": "sticker-file-id" } }),
            unix_now_secs(),
        );
        rig.telegram.push_updates(json!([oversized, pdf, sticker]));
        let report = rig.poll_once().await.expect("refusal poll");
        assert_eq!(report.fetched, 3);
        assert_eq!(report.inserted, 3);
        assert_eq!(report.dispatched, 3);
        assert!(rig.telegram.get_file_requests().is_empty());
        assert!(rig.telegram.file_download_requests().is_empty());
        assert!(rig.opencode.prompt_requests().is_empty());
        assert!(rig.opencode.session_create_requests().is_empty());
        assert!(rig.active_runs().is_empty());
        let texts = rig.telegram.sent_texts();
        assert_eq!(
            texts
                .iter()
                .filter(|text| *text == IMAGE_TOO_LARGE_REPLY)
                .count(),
            1,
            "{texts:?}"
        );
        assert_eq!(
            texts
                .iter()
                .filter(|text| *text == ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY)
                .count(),
            2,
            "{texts:?}"
        );
        for update_id in [130, 131, 132] {
            assert_eq!(rig.row(update_id).status, InboxStatus::Done);
        }
        assert_eq!(
            rig.row(130).attachment.as_ref().map(|a| a.is_oversized()),
            Some(true)
        );
        assert!(rig.row(131).attachment.is_none());
        assert!(rig.row(132).attachment.is_none());
    }

    #[tokio::test]
    async fn duplicate_image_update_redelivery_does_not_duplicate_prompt_or_download() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let bytes = image_bytes_for(ImageMime::Png);
        rig.telegram
            .set_image_file("dup-file-id", "documents/dup.png", bytes.clone());
        let update = image_message_update(
            140,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("duplicate image"),
            document_payload(
                "dup-file-id",
                "image/png",
                Some(bytes.len() as u64),
                Some("dup.png"),
            ),
            unix_now_secs(),
        );
        rig.telegram.push_updates(json!([update.clone()]));
        let first = rig.poll_once().await.expect("first poll");
        assert_eq!(first.inserted, 1);
        assert_eq!(first.dispatched, 1);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);

        rig.telegram.push_updates(json!([update]));
        let second = rig.poll_once().await.expect("redelivery poll");
        assert_eq!(second.fetched, 1);
        assert_eq!(second.inserted, 0);
        assert_eq!(second.dispatched, 0);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert_eq!(rig.rows().len(), 1);
    }

    #[tokio::test]
    async fn stale_image_via_poller_confirms_once_and_discard_never_runs() {
        let base = unix_now_secs();
        let clock = TestClock::new(base);
        let mut rig = TestRig::with_clock(vec![OWNER_ID], clock.clone()).await;
        let bytes = image_bytes_for(ImageMime::Png);
        rig.telegram
            .set_image_file("stale-file-id", "documents/stale.png", bytes.clone());
        let stale_update = image_message_update(
            150,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("stale poll image"),
            document_payload(
                "stale-file-id",
                "image/png",
                Some(bytes.len() as u64),
                Some("stale.png"),
            ),
            base - 1_000,
        );
        rig.telegram.push_updates(json!([stale_update]));
        let report = rig.poll_once().await.expect("stale poll");
        assert_eq!(report.inserted, 1);
        assert_eq!(report.dispatched, 1);
        assert!(rig.telegram.get_file_requests().is_empty());
        assert!(rig.telegram.file_download_requests().is_empty());
        assert!(rig.opencode.prompt_requests().is_empty());
        let keyboard = rig.telegram.last_reply_markup().expect("stale keyboard");
        let confirm_data = keyboard_callback_data(&keyboard, STALE_MESSAGE_SEND_BUTTON_TEXT);
        let confirm_update = callback_update(
            151,
            "cb-stale-confirm",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&confirm_data),
        );
        rig.telegram.push_updates(json!([confirm_update]));
        let confirm_report = rig.poll_once().await.expect("confirm poll");
        assert_eq!(confirm_report.fetched, 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 1);
        assert_prompt_files(&prompts[0], "stale poll image", ImageMime::Png, &bytes);
        assert_eq!(rig.active_runs().len(), 1);
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_STALE_CONFIRMED_REPLY)
        );

        // Replayed confirmation callback cannot execute twice.
        let replay = callback_update(
            152,
            "cb-stale-confirm-replay",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&confirm_data),
        );
        rig.telegram.push_updates(json!([replay]));
        rig.poll_once().await.expect("replay poll");
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_UNAVAILABLE_REPLY)
        );

        // A second stale image discarded via callback never downloads or runs.
        let discard_update = image_message_update(
            153,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("stale discard image"),
            document_payload("stale-file-id", "image/png", Some(bytes.len() as u64), None),
            base - 1_000,
        );
        rig.telegram.push_updates(json!([discard_update]));
        rig.poll_once().await.expect("second stale poll");
        let keyboard = rig.telegram.last_reply_markup().expect("second keyboard");
        let discard_data = keyboard_callback_data(&keyboard, STALE_MESSAGE_DISCARD_BUTTON_TEXT);
        let discard_callback = callback_update(
            154,
            "cb-stale-discard",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&discard_data),
        );
        rig.telegram.push_updates(json!([discard_callback]));
        rig.poll_once().await.expect("discard poll");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_STALE_DISCARDED_REPLY)
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
    }

    #[tokio::test]
    async fn busy_image_queue_via_poller_preserves_metadata_and_dispatches_after_success() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let (session_id, first_prompt_id) = rig.start_active_run("first text").await;
        let bytes = image_bytes_for(ImageMime::WebP);
        rig.telegram
            .set_image_file("busy-poll-file", "documents/busy.webp", bytes.clone());
        let busy_update = image_message_update(
            160,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("busy poll image"),
            document_payload(
                "busy-poll-file",
                "image/webp",
                Some(bytes.len() as u64),
                Some("busy.webp"),
            ),
            unix_now_secs(),
        );
        rig.telegram.push_updates(json!([busy_update]));
        let report = rig.poll_once().await.expect("busy poll");
        assert_eq!(report.inserted, 1);
        assert_eq!(report.dispatched, 1);
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![BUSY_SESSION_REPLY.to_owned()]
        );
        assert!(rig.telegram.get_file_requests().is_empty());
        assert!(rig.telegram.file_download_requests().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.row(160).status, InboxStatus::Done);
        assert_eq!(
            rig.row(160).attachment.as_ref().map(|a| a.mime),
            Some(ImageMime::WebP)
        );
        let (queue_data, interrupt_data) = rig.busy_callback_data();
        assert!(interrupt_data.starts_with("x:"));
        let queue_callback = callback_update(
            161,
            "cb-busy-queue",
            OWNER_ID,
            CHAT_ID,
            "private",
            Some(&queue_data),
        );
        rig.telegram.push_updates(json!([queue_callback]));
        rig.poll_once().await.expect("queue poll");
        assert_eq!(
            rig.telegram
                .answer_callback_requests()
                .last()
                .expect("answer")["text"],
            json!(CALLBACK_QUEUED_REPLY)
        );
        assert!(rig.telegram.get_file_requests().is_empty());
        assert!(rig.telegram.file_download_requests().is_empty());
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        let queued = lock_store(&rig.store)
            .list_queued_prompts(&session_id)
            .expect("queued");
        assert_eq!(queued.len(), 1);
        assert_eq!(queued[0].prompt_text, "busy poll image");
        assert_eq!(
            queued[0].attachment.as_ref().map(|a| a.mime),
            Some(ImageMime::WebP)
        );

        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&first_prompt_id));
        rig.dialogue
            .handle_server_event(&execution_event("session.execution.succeeded", &session_id))
            .await
            .expect("success event");
        rig.drain_outbox().await;
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        let prompts = rig.opencode.prompt_requests();
        assert_eq!(prompts.len(), 2);
        assert_prompt_files(&prompts[1], "busy poll image", ImageMime::WebP, &bytes);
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
    async fn poller_image_download_and_prompt_failures_notify_safely_without_retry() {
        // Download failure: safe refusal, no prompt/run, no automatic retry.
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        rig.telegram
            .fail_next_get_file(500, "internal test-token SECRET error");
        rig.telegram.set_image_file(
            "fail-file",
            "photos/fail.jpg",
            image_bytes_for(ImageMime::Jpeg),
        );
        let update = image_message_update(
            170,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("download fails"),
            photo_payload("fail-file", 100, 100, Some(10)),
            unix_now_secs(),
        );
        rig.telegram.push_updates(json!([update]));
        let report = rig.poll_once().await.expect("download failure poll");
        assert_eq!(report.dispatched, 1);
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![IMAGE_DOWNLOAD_FAILED_REPLY.to_owned()]
        );
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert!(rig.telegram.file_download_requests().is_empty());
        assert!(rig.opencode.prompt_requests().is_empty());
        assert!(rig.active_runs().is_empty());
        assert_eq!(rig.row(170).status, InboxStatus::Done);

        // OpenCode prompt failure: run failed, honest reply, no replay.
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let bytes = image_bytes_for(ImageMime::Jpeg);
        rig.telegram
            .set_image_file("prompt-fail-file", "photos/prompt_fail.jpg", bytes.clone());
        rig.opencode.fail_prompt(500);
        let update = image_message_update(
            171,
            OWNER_ID,
            CHAT_ID,
            "private",
            Some("prompt fails"),
            photo_payload("prompt-fail-file", 100, 100, Some(bytes.len() as u64)),
            unix_now_secs(),
        );
        rig.telegram.push_updates(json!([update]));
        rig.poll_once().await.expect("prompt failure poll");
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![PROMPT_FAILED_REPLY.to_owned()]
        );
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
        assert_eq!(rig.telegram.file_download_requests().len(), 1);
        assert!(rig.active_runs().is_empty());
        assert_eq!(
            lock_store(&rig.store)
                .get_run(1)
                .expect("run lookup")
                .expect("run")
                .status,
            RunStatus::Failed
        );
        // Further polling never replays the prompt.
        rig.poll_once().await.expect("idle poll");
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.telegram.get_file_requests().len(), 1);
    }
}
