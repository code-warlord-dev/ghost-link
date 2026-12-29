//! Telegram long-polling loop with SQLite inbox persistence.
//!
//! Phase 2.1b implements the core ordering required by the security model:
//!
//! 1. Fetch updates with `getUpdates` using the current offset.
//! 2. Unsupported updates advance the offset immediately; rejected messages
//!    (not allowlisted, missing sender, or not a private chat) advance the
//!    offset silently with no inbox row and no reply.
//! 3. Admitted messages are inserted into the SQLite inbox first. Only after
//!    the insert call returns is the offset advanced, and only newly inserted
//!    rows are queued for dispatch; duplicate `update_id` values are ignored.
//! 4. Newly inserted rows are transitioned `received` -> `dispatching`, their
//!    stub reply is sent, and on success the row is marked `done`.
//!
//! Telegram only confirms an offset when it is sent in the *next*
//! `getUpdates` call; `poll_once` does not call `getUpdates` again after
//! dispatching. Logs carry identifiers, statuses, and counts only; message
//! text is never logged.
//!
//! Limitations in Phase 2.1b: the OpenCode backend is not connected, so
//! commands and plain text receive honest stub replies. If `sendMessage`
//! fails, the row stays `dispatching` (and later rows in the same batch stay
//! `received`) and `poll_once` returns an error; the outer loop backs off.
//! Automatic recovery/outbox handling and startup inbox replay are later
//! phases. No real prompt is sent, so there is no automatic prompt replay.

use std::time::{SystemTime, UNIX_EPOCH};

use ghost_link_core::{AcceptedUpdate, Admission, Command, admit_update};
use ghost_link_store::{NewInboxEntry, Store, StoreError};
use ghost_link_tg::{TelegramClient, TelegramError, Update};
use thiserror::Error;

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
    /// Number of replies sent and inbox rows marked `done`.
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
    Store(#[from] StoreError),
}

/// Long-polling Telegram update processor backed by the SQLite inbox.
pub struct Poller {
    client: TelegramClient,
    store: Store,
    allowed_user_ids: Vec<u64>,
    next_offset: Option<i64>,
    poll_timeout_secs: u64,
}

impl Poller {
    /// Creates a poller with no initial offset and the default poll timeout.
    pub fn new(client: TelegramClient, store: Store, allowed_user_ids: Vec<u64>) -> Self {
        Self {
            client,
            store,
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
    /// fails, and [`PollError::Store`] when an inbox operation fails. A store
    /// insert failure does not advance the offset for that update, so Telegram
    /// can redeliver it. A send failure leaves the row in `dispatching`.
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
                            let inserted = self.store.insert_received(&entry)?;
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
            if !self.store.mark_dispatching(update_id)? {
                continue;
            }

            let reply = reply_for(&accepted);
            match self.client.send_message(accepted.chat_id(), reply).await {
                Ok(()) => {
                    if self.store.mark_done(update_id)? {
                        report.dispatched += 1;
                    } else {
                        tracing::warn!(
                            update_id,
                            "inbox row was not dispatching while marking done"
                        );
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        update_id,
                        chat_id = accepted.chat_id(),
                        error = %error,
                        "failed to send Telegram reply; leaving inbox row dispatching"
                    );
                    return Err(PollError::Telegram(error));
                }
            }
        }

        Ok(report)
    }

    fn acknowledge(&mut self, update_id: i64) {
        let next = update_id.saturating_add(1);
        self.next_offset = Some(self.next_offset.map_or(next, |current| current.max(next)));
    }
}

/// Returns the Phase 2.1b stub reply for an admitted update.
///
/// Replies are static English strings without user-supplied content or
/// sensitive data. `/new` and plain text honestly state that the OpenCode
/// backend is not connected yet.
pub fn reply_for(accepted: &AcceptedUpdate) -> &'static str {
    match accepted.command() {
        Some(Command::Start) => "GhostLink is running. Use /help to see available commands.",
        Some(Command::Help) => {
            "/start — show greeting\n/help — show this help\n/new — start a new OpenCode session (backend not connected yet)\n/status — show GhostLink status"
        }
        Some(Command::New) => {
            "The OpenCode backend is not connected yet. Session creation will be available once the backend adapter is wired."
        }
        Some(Command::Status) => "GhostLink is running. OpenCode backend: not connected yet.",
        None => "The OpenCode backend is not connected yet; prompts cannot be sent yet.",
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
    use super::*;
    use std::time::Duration;

    use ghost_link_core::{ChatKind, MessageUpdate, Redacted};
    use ghost_link_store::InboxStatus;
    use ghost_link_tg::Url;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::task::JoinHandle;

    const TEST_TOKEN: &str = "test-token";
    const OWNER_ID: u64 = 123_456_789;
    const STRANGER_ID: u64 = 555_555_555;
    const CHAT_ID: i64 = 123_456_789;
    const STRANGER_CHAT_ID: i64 = 555_555_555;
    const GROUP_CHAT_ID: i64 = -100_123_456;
    const MESSAGE_DATE: i64 = 1_767_000_000;
    const CALL_TIMEOUT: Duration = Duration::from_secs(5);

    struct MockResponse {
        status: u16,
        body: Value,
    }

    impl MockResponse {
        fn ok(result: Value) -> Self {
            Self {
                status: 200,
                body: json!({ "ok": true, "result": result }),
            }
        }

        fn api_error(status: u16, code: i64, description: &str) -> Self {
            Self {
                status,
                body: json!({
                    "ok": false,
                    "error_code": code,
                    "description": description
                }),
            }
        }
    }

    struct CapturedRequest {
        method: String,
        target: String,
        body: Value,
    }

    async fn start_mock(responses: Vec<MockResponse>) -> (Url, JoinHandle<Vec<CapturedRequest>>) {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind mock listener");
        let addr = listener.local_addr().expect("mock listener address");
        let handle = tokio::spawn(async move {
            let mut captured = Vec::with_capacity(responses.len());
            for response in responses {
                let accept = tokio::time::timeout(CALL_TIMEOUT, listener.accept())
                    .await
                    .expect("mock accept timed out");
                let (mut stream, _) = accept.expect("mock accept failed");
                let request = tokio::time::timeout(CALL_TIMEOUT, read_request(&mut stream))
                    .await
                    .expect("mock request read timed out");
                captured.push(request);

                let body = response.body.to_string();
                let head = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    response.status,
                    reason_phrase(response.status),
                    body.len()
                );
                stream
                    .write_all(head.as_bytes())
                    .await
                    .expect("write mock response head");
                stream
                    .write_all(body.as_bytes())
                    .await
                    .expect("write mock response body");
                stream.flush().await.expect("flush mock response");
                let _ = stream.shutdown().await;
            }
            captured
        });
        let base_url = Url::parse(&format!("http://{addr}/")).expect("parse mock base URL");
        (base_url, handle)
    }

    async fn read_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut buffer = Vec::new();
        let mut chunk = [0u8; 4096];
        let header_end = loop {
            let read = stream.read(&mut chunk).await.expect("read request headers");
            assert!(read > 0, "connection closed before request headers");
            buffer.extend_from_slice(&chunk[..read]);
            if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
                break position + 4;
            }
            assert!(buffer.len() < 64 * 1024, "request headers too large");
        };

        let header_text = std::str::from_utf8(&buffer[..header_end - 4]).expect("UTF-8 headers");
        let mut lines = header_text.split("\r\n");
        let request_line = lines.next().expect("request line");
        let mut request_parts = request_line.split_whitespace();
        let method = request_parts.next().expect("request method").to_owned();
        let target = request_parts.next().expect("request target").to_owned();

        let mut content_length = 0usize;
        for line in lines {
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("content-length")
            {
                content_length = value.trim().parse().expect("valid Content-Length");
            }
        }

        let total = header_end + content_length;
        while buffer.len() < total {
            let read = stream.read(&mut chunk).await.expect("read request body");
            assert!(read > 0, "connection closed before request body");
            buffer.extend_from_slice(&chunk[..read]);
        }
        let body = if content_length == 0 {
            Value::Null
        } else {
            serde_json::from_slice(&buffer[header_end..total]).expect("JSON request body")
        };

        CapturedRequest {
            method,
            target,
            body,
        }
    }

    fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
        haystack
            .windows(needle.len())
            .position(|window| window == needle)
    }

    fn reason_phrase(status: u16) -> &'static str {
        match status {
            200 => "OK",
            400 => "Bad Request",
            409 => "Conflict",
            429 => "Too Many Requests",
            _ => "Error",
        }
    }

    fn test_client(base_url: Url) -> TelegramClient {
        TelegramClient::with_base_url(Redacted::new(TEST_TOKEN.to_owned()), base_url)
            .expect("build test client")
    }

    async fn await_poll(poller: &mut Poller) -> Result<PollReport, PollError> {
        tokio::time::timeout(CALL_TIMEOUT, poller.poll_once())
            .await
            .expect("poll_once timed out")
    }

    async fn finish_mock(server: JoinHandle<Vec<CapturedRequest>>) -> Vec<CapturedRequest> {
        tokio::time::timeout(CALL_TIMEOUT, server)
            .await
            .expect("mock server timed out")
            .expect("mock server task panicked")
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

    fn start_reply() -> &'static str {
        "GhostLink is running. Use /help to see available commands."
    }

    fn assert_get_updates_request(request: &CapturedRequest) {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/bottest-token/getUpdates");
        assert_eq!(
            request.body["allowed_updates"],
            json!(["message", "callback_query", "stopped_message_generation"])
        );
        assert_eq!(request.body["timeout"], json!(DEFAULT_POLL_TIMEOUT_SECS));
    }

    fn assert_no_sensitive_fields(request: &CapturedRequest, prompt: &str) {
        let rendered = request.body.to_string();
        assert!(!rendered.contains(TEST_TOKEN), "{rendered}");
        assert!(!rendered.contains(prompt), "{rendered}");
    }

    #[tokio::test]
    async fn allowed_private_start_inserts_inbox_dispatches_and_confirms_offset_next_poll() {
        let update = message_update(101, OWNER_ID, CHAT_ID, "private", Some("/start"));
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([update])),
            MockResponse::ok(json!({ "message_id": 42 })),
            MockResponse::ok(json!([])),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let first = await_poll(&mut poller).await.expect("first poll");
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
        let second = await_poll(&mut poller).await.expect("second poll");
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

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 3);
        assert_get_updates_request(&requests[0]);
        let first_body = requests[0].body.as_object().expect("JSON object body");
        assert!(!first_body.contains_key("offset"));

        assert_eq!(requests[1].method, "POST");
        assert_eq!(requests[1].target, "/bottest-token/sendMessage");
        assert_eq!(
            requests[1].body,
            json!({ "chat_id": CHAT_ID, "text": start_reply() })
        );
        assert_no_sensitive_fields(&requests[1], "/start");

        assert_get_updates_request(&requests[2]);
        assert_eq!(requests[2].body["offset"], json!(102));

        let row = poller.store.get(101).expect("get row").expect("row exists");
        assert_eq!(row.update_id, 101);
        assert_eq!(row.from_id, OWNER_ID);
        assert_eq!(row.chat_id, CHAT_ID);
        assert_eq!(row.text.as_deref(), Some("/start"));
        assert_eq!(row.message_date, MESSAGE_DATE);
        assert_eq!(row.status, InboxStatus::Done);
        assert_eq!(poller.store.list_all().expect("list_all").len(), 1);
    }

    #[tokio::test]
    async fn stranger_private_start_is_silent_and_offset_advances() {
        let update = message_update(
            111,
            STRANGER_ID,
            STRANGER_CHAT_ID,
            "private",
            Some("/start"),
        );
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([update])),
            MockResponse::ok(json!([])),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let first = await_poll(&mut poller).await.expect("first poll");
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
        let second = await_poll(&mut poller).await.expect("second poll");
        assert_eq!(second.fetched, 0);

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 2);
        assert_get_updates_request(&requests[0]);
        assert!(!requests[0].body.as_object().unwrap().contains_key("offset"));
        assert_get_updates_request(&requests[1]);
        assert_eq!(requests[1].body["offset"], json!(112));
        assert!(
            requests
                .iter()
                .all(|request| request.target == "/bottest-token/getUpdates"),
            "stranger update must not produce sendMessage"
        );
        assert!(poller.store.list_all().expect("list_all").is_empty());
    }

    #[tokio::test]
    async fn group_message_from_allowed_user_is_silent_and_offset_advances() {
        let update = message_update(121, OWNER_ID, GROUP_CHAT_ID, "group", Some("/start"));
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([update])),
            MockResponse::ok(json!([])),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let first = await_poll(&mut poller).await.expect("first poll");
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
        let second = await_poll(&mut poller).await.expect("second poll");
        assert_eq!(second.fetched, 0);

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 2);
        assert_get_updates_request(&requests[0]);
        assert_get_updates_request(&requests[1]);
        assert_eq!(requests[1].body["offset"], json!(122));
        assert!(
            requests
                .iter()
                .all(|request| request.target == "/bottest-token/getUpdates"),
            "group message must not produce sendMessage"
        );
        assert!(poller.store.list_all().expect("list_all").is_empty());
    }

    #[tokio::test]
    async fn duplicate_update_redelivery_is_not_dispatched_twice() {
        let update = message_update(131, OWNER_ID, CHAT_ID, "private", Some("/start"));
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([update.clone()])),
            MockResponse::ok(json!({ "message_id": 42 })),
            MockResponse::ok(json!([update])),
            MockResponse::ok(json!([])),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let first = await_poll(&mut poller).await.expect("first poll");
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

        let second = await_poll(&mut poller).await.expect("second poll");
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

        let third = await_poll(&mut poller).await.expect("third poll");
        assert_eq!(third.fetched, 0);

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 4);
        assert_get_updates_request(&requests[0]);
        assert!(!requests[0].body.as_object().unwrap().contains_key("offset"));
        let send_count = requests
            .iter()
            .filter(|request| request.target == "/bottest-token/sendMessage")
            .count();
        assert_eq!(
            send_count, 1,
            "duplicate update must not send a second reply"
        );
        assert_get_updates_request(&requests[2]);
        assert_eq!(requests[2].body["offset"], json!(132));
        assert_get_updates_request(&requests[3]);
        assert_eq!(requests[3].body["offset"], json!(132));

        let rows = poller.store.list_all().expect("list_all");
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].status, InboxStatus::Done);
        assert_eq!(rows[0].update_id, 131);
    }

    #[tokio::test]
    async fn preexisting_inbox_row_is_not_dispatched_or_modified() {
        let store = Store::open_in_memory().expect("open in-memory store");
        let original = NewInboxEntry {
            update_id: 141,
            from_id: OWNER_ID,
            chat_id: CHAT_ID,
            text: Some("original text".to_owned()),
            message_date: MESSAGE_DATE,
            received_at: 1_767_000_050,
        };
        assert!(store.insert_received(&original).expect("preinsert"));
        let stored_before = store.get(141).expect("get").expect("row exists");

        let update = message_update(141, OWNER_ID, CHAT_ID, "private", Some("/start"));
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([update])),
            MockResponse::ok(json!([])),
        ])
        .await;
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let first = await_poll(&mut poller).await.expect("first poll");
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
        let second = await_poll(&mut poller).await.expect("second poll");
        assert_eq!(second.fetched, 0);

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 2);
        assert_get_updates_request(&requests[0]);
        assert_get_updates_request(&requests[1]);
        assert_eq!(requests[1].body["offset"], json!(142));
        assert!(
            requests
                .iter()
                .all(|request| request.target == "/bottest-token/getUpdates"),
            "preexisting row must not be dispatched"
        );
        assert_eq!(poller.store.get(141).expect("get").unwrap(), stored_before);
        assert_eq!(stored_before.status, InboxStatus::Received);
    }

    #[tokio::test]
    async fn unsupported_update_is_ignored_and_offset_advances() {
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([
                { "update_id": 151, "callback_query": { "id": "fake-callback" } }
            ])),
            MockResponse::ok(json!([])),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let first = await_poll(&mut poller).await.expect("first poll");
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
        let second = await_poll(&mut poller).await.expect("second poll");
        assert_eq!(second.fetched, 0);

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 2);
        assert_get_updates_request(&requests[0]);
        assert_get_updates_request(&requests[1]);
        assert_eq!(requests[1].body["offset"], json!(152));
        assert!(poller.store.list_all().expect("list_all").is_empty());
    }

    #[tokio::test]
    async fn plain_text_from_allowed_user_receives_stub_reply_and_row_is_done() {
        const PROMPT: &str = "sensitive prompt body that must not be echoed";
        let update = message_update(161, OWNER_ID, CHAT_ID, "private", Some(PROMPT));
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([update])),
            MockResponse::ok(json!({ "message_id": 43 })),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let report = await_poll(&mut poller).await.expect("poll");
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

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 2);
        assert_get_updates_request(&requests[0]);
        assert_eq!(requests[1].target, "/bottest-token/sendMessage");
        assert_eq!(
            requests[1].body,
            json!({
                "chat_id": CHAT_ID,
                "text": "The OpenCode backend is not connected yet; prompts cannot be sent yet."
            })
        );
        assert_no_sensitive_fields(&requests[1], PROMPT);

        let row = poller.store.get(161).expect("get").expect("row exists");
        assert_eq!(row.status, InboxStatus::Done);
        assert_eq!(row.text.as_deref(), Some(PROMPT));
    }

    #[tokio::test]
    async fn batch_dispatches_newly_inserted_updates_in_order() {
        let first_update = message_update(171, OWNER_ID, CHAT_ID, "private", Some("/start"));
        let second_update = message_update(172, OWNER_ID, CHAT_ID, "private", Some("hello"));
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([first_update, second_update])),
            MockResponse::ok(json!({ "message_id": 44 })),
            MockResponse::ok(json!({ "message_id": 45 })),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let report = await_poll(&mut poller).await.expect("poll");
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

        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 3);
        assert_get_updates_request(&requests[0]);
        assert_eq!(requests[1].target, "/bottest-token/sendMessage");
        assert_eq!(requests[1].body["text"], json!(start_reply()));
        assert_eq!(requests[2].target, "/bottest-token/sendMessage");
        assert_eq!(
            requests[2].body["text"],
            json!("The OpenCode backend is not connected yet; prompts cannot be sent yet.")
        );
        let rows = poller.store.list_all().expect("list_all");
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row.status == InboxStatus::Done));
        assert_eq!(rows[0].update_id, 171);
        assert_eq!(rows[1].update_id, 172);
    }

    #[tokio::test]
    async fn send_failure_leaves_row_dispatching_and_propagates_error() {
        let update = message_update(181, OWNER_ID, CHAT_ID, "private", Some("/start"));
        let (base_url, server) = start_mock(vec![
            MockResponse::ok(json!([update])),
            MockResponse::api_error(400, 400, "Bad Request: chat not found"),
            MockResponse::ok(json!([])),
        ])
        .await;
        let store = Store::open_in_memory().expect("open in-memory store");
        let mut poller = Poller::new(test_client(base_url), store, vec![OWNER_ID]);

        let error = match await_poll(&mut poller).await {
            Ok(report) => panic!("expected send error, got {report:?}"),
            Err(error) => error,
        };
        let rendered = format!("{error}");
        assert!(
            rendered.contains("Bad Request: chat not found"),
            "{rendered}"
        );
        assert!(!rendered.contains(TEST_TOKEN), "{rendered}");
        assert!(matches!(
            error,
            PollError::Telegram(TelegramError::Api {
                error_code: 400,
                ..
            })
        ));
        assert_eq!(
            poller.store.get(181).expect("get").unwrap().status,
            InboxStatus::Dispatching
        );

        let second = await_poll(&mut poller).await.expect("second poll");
        assert_eq!(second.fetched, 0);
        let requests = finish_mock(server).await;
        assert_eq!(requests.len(), 3);
        assert_get_updates_request(&requests[0]);
        assert_eq!(requests[1].target, "/bottest-token/sendMessage");
        assert_get_updates_request(&requests[2]);
        assert_eq!(requests[2].body["offset"], json!(182));
        assert_eq!(
            poller.store.get(181).expect("get").unwrap().status,
            InboxStatus::Dispatching
        );
    }

    fn accepted_for_test(text: Option<&str>) -> AcceptedUpdate {
        let update = MessageUpdate {
            update_id: 1,
            from_id: Some(OWNER_ID),
            chat_id: CHAT_ID,
            chat_kind: ChatKind::Private,
            text: text.map(str::to_owned),
            message_date: MESSAGE_DATE,
        };
        match admit_update(&update, &[OWNER_ID]) {
            Admission::Accepted(accepted) => accepted,
            Admission::Rejected(reason) => panic!("test update must be accepted: {reason}"),
        }
    }

    #[test]
    fn reply_mapping_covers_every_phase_2_1_command_and_plain_text() {
        assert_eq!(
            reply_for(&accepted_for_test(Some("/start"))),
            "GhostLink is running. Use /help to see available commands."
        );
        assert_eq!(
            reply_for(&accepted_for_test(Some("/start@ghost_link_bot"))),
            "GhostLink is running. Use /help to see available commands."
        );
        assert_eq!(
            reply_for(&accepted_for_test(Some("/help"))),
            "/start — show greeting\n/help — show this help\n/new — start a new OpenCode session (backend not connected yet)\n/status — show GhostLink status"
        );
        assert_eq!(
            reply_for(&accepted_for_test(Some("/new"))),
            "The OpenCode backend is not connected yet. Session creation will be available once the backend adapter is wired."
        );
        assert_eq!(
            reply_for(&accepted_for_test(Some("/status"))),
            "GhostLink is running. OpenCode backend: not connected yet."
        );
        assert_eq!(
            reply_for(&accepted_for_test(Some("please run the tests"))),
            "The OpenCode backend is not connected yet; prompts cannot be sent yet."
        );
        assert_eq!(
            reply_for(&accepted_for_test(None)),
            "The OpenCode backend is not connected yet; prompts cannot be sent yet."
        );
    }
}
