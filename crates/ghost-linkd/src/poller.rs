//! Telegram long-polling loop with SQLite inbox persistence and dialogue dispatch.
//!
//! The poller preserves the Phase 2.1 ordering guarantees:
//!
//! 1. Fetch updates with `getUpdates` using the current offset.
//! 2. Unsupported updates advance the offset immediately; rejected messages
//!    (not allowlisted, missing sender, or not a private chat) advance the
//!    offset silently with no inbox row and no reply.
//! 3. Admitted messages are inserted into the SQLite inbox first. Only after
//!    the insert call returns is the offset advanced, and only newly inserted
//!    rows are queued for dispatch; duplicate `update_id` values are ignored.
//! 4. Newly inserted rows are transitioned `received` -> `dispatching`, handed
//!    to the OpenCode-aware [`Dialogue`] handler, and on success marked `done`.
//!
//! Telegram only confirms an offset when it is sent in the *next*
//! `getUpdates` call; `poll_once` does not call `getUpdates` again after
//! dispatching. Logs carry identifiers, statuses, and counts only; message
//! text is never logged.
//!
//! If `sendMessage` fails, the row stays `dispatching` (and later rows in the
//! same batch stay `received`) and `poll_once` returns an error; the outer loop
//! backs off. A prompt API failure is handled inside the dialogue handler: the
//! run is marked `failed`, the user receives an honest reply, and the prompt is
//! never retried automatically.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ghost_link_core::{Admission, admit_update};
use ghost_link_store::NewInboxEntry;
use ghost_link_tg::{TelegramClient, TelegramError, Update};
use thiserror::Error;

use crate::dialogue::{Dialogue, RuntimeError, lock_store};

/// Update types requested from Telegram long polling.
pub const ALLOWED_UPDATES: &[&str] = &["message", "callback_query", "stopped_message_generation"];
/// Long-polling timeout passed to `getUpdates`, in seconds.
pub const DEFAULT_POLL_TIMEOUT_SECS: u64 = 25;

/// Summary of one `poll_once` iteration.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PollReport {
    /// Number of updates returned by `getUpdates`.
    pub fetched: usize,
    /// Number of admitted updates newly inserted into the inbox.
    pub inserted: usize,
    /// Number of inbox rows dispatched successfully (marked `done`).
    pub dispatched: usize,
    /// Number of messages rejected by ingress admission.
    pub rejected: usize,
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
        }
    }

    /// Runs one long-polling iteration: fetch, admit, persist, then dispatch.
    ///
    /// The offset advanced during this iteration is only sent to Telegram on
    /// the next `get_updates` call inside a subsequent `poll_once`.
    ///
    /// # Errors
    ///
    /// Returns [`PollError::Telegram`] when `getUpdates` or `sendMessage`
    /// fails, and [`PollError::Store`] when an inbox or dialogue store
    /// operation fails. A store insert failure does not advance the offset for
    /// that update, so Telegram can redeliver it. A send failure leaves the row
    /// in `dispatching`.
    pub async fn poll_once(&mut self) -> Result<PollReport, PollError> {
        let updates = self
            .client
            .get_updates(self.next_offset, self.poll_timeout_secs, ALLOWED_UPDATES)
            .await?;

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
                            let entry = NewInboxEntry::from_accepted(&accepted, unix_now());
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

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use ghost_link_core::RunStatus;
    use ghost_link_store::{InboxEntry, InboxStatus, NewInboxEntry, RunRecord, Store};
    use ghost_link_tg::TelegramError;
    use serde_json::{Value, json};

    use super::*;
    use crate::dialogue::{BUSY_SESSION_REPLY, Dialogue, PROMPT_FAILED_REPLY, START_REPLY};
    use crate::test_support::{MockOpencode, MockTelegram, TEST_TELEGRAM_TOKEN};

    const OWNER_ID: u64 = 123_456_789;
    const STRANGER_ID: u64 = 555_555_555;
    const CHAT_ID: i64 = 123_456_789;
    const STRANGER_CHAT_ID: i64 = 555_555_555;
    const GROUP_CHAT_ID: i64 = -100_123_456;
    const MESSAGE_DATE: i64 = 1_767_000_000;
    const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";

    struct TestRig {
        telegram: MockTelegram,
        opencode: MockOpencode,
        store: Arc<Mutex<Store>>,
        poller: Poller,
    }

    impl TestRig {
        async fn new(allowed: Vec<u64>) -> Self {
            let telegram = MockTelegram::start().await;
            let opencode = MockOpencode::start().await;
            let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
            let telegram_client = Arc::new(telegram.client());
            let opencode_client = Arc::new(opencode.client());
            let dialogue = Arc::new(Dialogue::new(
                Arc::clone(&telegram_client),
                opencode_client,
                Arc::clone(&store),
                PathBuf::from(PROJECT_DIR),
            ));
            let poller = Poller::new(telegram_client, dialogue, allowed);
            Self {
                telegram,
                opencode,
                store,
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

        fn get_updates_requests(&self) -> Vec<crate::test_support::MockRequest> {
            self.telegram
                .requests()
                .into_iter()
                .filter(|request| request.target == "/bottest-token/getUpdates")
                .collect()
        }
    }

    fn message_update(
        update_id: i64,
        from_id: u64,
        chat_id: i64,
        chat_type: &str,
        text: Option<&str>,
    ) -> Value {
        let mut message = json!({
            "message_id": 1,
            "from": { "id": from_id, "is_bot": false, "first_name": "Test" },
            "chat": { "id": chat_id, "type": chat_type },
            "date": MESSAGE_DATE,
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
        let update = message_update(101, OWNER_ID, CHAT_ID, "private", Some("/start"));
        rig.telegram.push_updates(json!([update]));

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
                unsupported: 0,
            }
        );
        let second = rig.poller.poll_once().await.expect("second poll");
        assert_eq!(
            second,
            PollReport {
                fetched: 0,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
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
        assert_eq!(row.message_date, MESSAGE_DATE);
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

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 1,
                unsupported: 0,
            }
        );
        let second = rig.poller.poll_once().await.expect("second poll");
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

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 1,
                unsupported: 0,
            }
        );
        let second = rig.poller.poll_once().await.expect("second poll");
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

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
                unsupported: 0,
            }
        );
        let second = rig.poller.poll_once().await.expect("second poll");
        assert_eq!(
            second,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                unsupported: 0,
            }
        );
        let third = rig.poller.poll_once().await.expect("third poll");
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

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                unsupported: 0,
            }
        );
        let second = rig.poller.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);

        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(142));
        assert_eq!(rig.row(141), stored_before);
        assert_eq!(stored_before.status, InboxStatus::Received);
    }

    #[tokio::test]
    async fn unsupported_update_is_ignored_and_offset_advances() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        rig.telegram.push_updates(json!([
            { "update_id": 151, "callback_query": { "id": "fake-callback" } }
        ]));

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 0,
                dispatched: 0,
                rejected: 0,
                unsupported: 1,
            }
        );
        let second = rig.poller.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);
        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.opencode.requests().is_empty());
        assert!(rig.rows().is_empty());
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(152));
    }

    #[tokio::test]
    async fn plain_text_auto_creates_session_sends_one_prompt_and_marks_inbox_done() {
        const PROMPT: &str = "sensitive prompt body that must not be echoed";
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(161, OWNER_ID, CHAT_ID, "private", Some(PROMPT));
        rig.telegram.push_updates(json!([update]));

        let report = rig.poller.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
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

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(first.inserted, 1);
        assert_eq!(first.dispatched, 1);
        let second = rig.poller.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 1);
        assert_eq!(second.inserted, 0);
        assert_eq!(second.dispatched, 0);
        let _ = rig.poller.poll_once().await.expect("third poll");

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

        let report = rig.poller.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 2,
                inserted: 2,
                dispatched: 2,
                rejected: 0,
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
    async fn send_failure_leaves_row_dispatching_and_propagates_error() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let update = message_update(191, OWNER_ID, CHAT_ID, "private", Some("/start"));
        rig.telegram.push_updates(json!([update]));
        rig.telegram
            .fail_next_send(400, "Bad Request: chat not found");

        let error = match rig.poller.poll_once().await {
            Ok(report) => panic!("expected send error, got {report:?}"),
            Err(error) => error,
        };
        let rendered = format!("{error}");
        assert!(
            rendered.contains("Bad Request: chat not found"),
            "{rendered}"
        );
        assert!(!rendered.contains(TEST_TELEGRAM_TOKEN), "{rendered}");
        assert!(matches!(
            error,
            PollError::Telegram(TelegramError::Api {
                error_code: 400,
                ..
            })
        ));
        assert_eq!(rig.row(191).status, InboxStatus::Dispatching);

        let second = rig.poller.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);
        assert_eq!(rig.row(191).status, InboxStatus::Dispatching);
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

        let first = rig.poller.poll_once().await.expect("first poll");
        assert_eq!(
            first,
            PollReport {
                fetched: 1,
                inserted: 1,
                dispatched: 1,
                rejected: 0,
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

        let second = rig.poller.poll_once().await.expect("second poll");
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
    async fn busy_session_rejects_second_prompt_without_second_run_or_prompt() {
        let mut rig = TestRig::new(vec![OWNER_ID]).await;
        let first = message_update(211, OWNER_ID, CHAT_ID, "private", Some("first prompt"));
        let second = message_update(212, OWNER_ID, CHAT_ID, "private", Some("second prompt"));
        rig.telegram.push_updates(json!([first, second]));

        let report = rig.poller.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 2,
                inserted: 2,
                dispatched: 2,
                rejected: 0,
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
        assert_eq!(rig.active_runs().len(), 1);
        assert!(rig.rows().iter().all(|row| row.status == InboxStatus::Done));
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

        let report = rig.poller.poll_once().await.expect("poll");
        assert_eq!(
            report,
            PollReport {
                fetched: 3,
                inserted: 0,
                dispatched: 0,
                rejected: 2,
                unsupported: 1,
            }
        );
        assert!(rig.telegram.sent_texts().is_empty());
        assert!(rig.opencode.requests().is_empty());
        let second = rig.poller.poll_once().await.expect("second poll");
        assert_eq!(second.fetched, 0);
        assert_eq!(rig.get_updates_requests()[1].json()["offset"], json!(224));
    }
}
