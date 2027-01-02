//! Shared loopback mock servers and fixtures for `ghost-linkd` unit tests.
//!
//! All mock servers bind ephemeral loopback ports, require only fake
//! credentials, and never touch real Telegram or OpenCode networks.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, Once, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ghost_link_core::Redacted;
use ghost_link_opencode::{OpencodeClient, PINNED_OPENCODE_VERSION, Url};
use ghost_link_tg::TelegramClient;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

use crate::dialogue::Dialogue;
use crate::outbox::{OutboxProcessReport, OutboxWorker, unix_ms_now};

/// Fake Telegram token used by the mock Bot API.
pub const TEST_TELEGRAM_TOKEN: &str = "test-token";
/// Fake OpenCode password used by the mock server.
pub const TEST_OPENCODE_PASSWORD: &str = "not-a-real-password";

/// Returns the current wall-clock Unix timestamp in seconds.
pub fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}

thread_local! {
    static LOG_CAPTURE_BUFFER: RefCell<Option<Arc<Mutex<Vec<u8>>>>> = const { RefCell::new(None) };
}

struct CaptureWriter;

impl io::Write for CaptureWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        LOG_CAPTURE_BUFFER.with(|cell| {
            if let Some(target) = cell.borrow().as_ref() {
                target
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .extend_from_slice(buffer);
            }
        });
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct CaptureWriterFactory;

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for CaptureWriterFactory {
    type Writer = CaptureWriter;

    fn make_writer(&'a self) -> Self::Writer {
        CaptureWriter
    }
}

/// Thread-scoped log capture backed by one global test subscriber.
///
/// Using a global subscriber avoids `tracing` callsite-interest caching races
/// when tests run in parallel; each test only receives events emitted on its
/// own thread while the capture guard is alive.
pub struct LogCapture {
    buffer: Arc<Mutex<Vec<u8>>>,
}

impl LogCapture {
    /// Starts capturing logs on the current thread.
    pub fn start() -> Self {
        static INSTALL: Once = Once::new();
        INSTALL.call_once(|| {
            let subscriber = tracing_subscriber::fmt()
                .with_max_level(tracing::Level::TRACE)
                .with_ansi(false)
                .with_writer(CaptureWriterFactory)
                .finish();
            let _ = tracing::subscriber::set_global_default(subscriber);
        });
        let buffer = Arc::new(Mutex::new(Vec::new()));
        LOG_CAPTURE_BUFFER.with(|cell| {
            *cell.borrow_mut() = Some(Arc::clone(&buffer));
        });
        Self { buffer }
    }

    /// Returns captured UTF-8 log output.
    pub fn contents(&self) -> String {
        let bytes = self
            .buffer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        String::from_utf8(bytes).expect("captured logs must be UTF-8")
    }
}

impl Drop for LogCapture {
    fn drop(&mut self) {
        LOG_CAPTURE_BUFFER.with(|cell| {
            *cell.borrow_mut() = None;
        });
    }
}

/// Deterministic mutable clock for dialogue and poller tests.
#[derive(Clone)]
pub struct TestClock {
    now: Arc<AtomicI64>,
}

impl TestClock {
    /// Creates a clock set to `now` Unix seconds.
    pub fn new(now: i64) -> Self {
        Self {
            now: Arc::new(AtomicI64::new(now)),
        }
    }

    /// Returns the current clock value.
    pub fn now(&self) -> i64 {
        self.now.load(Ordering::SeqCst)
    }

    /// Sets the clock to `now` Unix seconds.
    pub fn set(&self, now: i64) {
        self.now.store(now, Ordering::SeqCst);
    }

    /// Advances the clock by `seconds` (may be negative).
    pub fn advance(&self, seconds: i64) {
        self.now.fetch_add(seconds, Ordering::SeqCst);
    }

    /// Returns a cloneable clock reader for injection.
    pub fn reader(&self) -> Arc<dyn Fn() -> i64 + Send + Sync> {
        let now = Arc::clone(&self.now);
        Arc::new(move || now.load(Ordering::SeqCst))
    }
}

/// One HTTP request captured by a mock server.
#[derive(Clone, Debug)]
pub struct MockRequest {
    /// HTTP method.
    pub method: String,
    /// Request target including any query string.
    pub target: String,
    /// Lowercase header map.
    pub headers: HashMap<String, String>,
    /// Raw request body.
    pub body: Vec<u8>,
    /// Monotonic arrival time used by concurrency timing tests.
    pub received_at: Instant,
}

impl MockRequest {
    /// Parses the request body as JSON.
    pub fn json(&self) -> Value {
        if self.body.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&self.body).expect("JSON request body")
        }
    }

    /// Returns a header value by case-insensitive name.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Returns the request path without any query string.
    pub fn path(&self) -> &str {
        self.target
            .split('?')
            .next()
            .unwrap_or(self.target.as_str())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn bind_loopback() -> (TcpListener, Url) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback mock listener");
    let address = listener.local_addr().expect("mock listener address");
    let url = Url::parse(&format!("http://{address}/")).expect("parse mock base URL");
    (listener, url)
}

async fn read_request(stream: &mut TcpStream) -> Option<MockRequest> {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
        if let Some(position) = find_bytes(&buffer, b"\r\n\r\n") {
            break position + 4;
        }
        if buffer.len() > 64 * 1024 {
            return None;
        }
    };

    let header_text = std::str::from_utf8(&buffer[..header_end - 4]).ok()?;
    let mut lines = header_text.split("\r\n");
    let request_line = lines.next()?;
    let mut request_parts = request_line.split_whitespace();
    let method = request_parts.next()?.to_owned();
    let target = request_parts.next()?.to_owned();

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let content_length = headers
        .get("content-length")
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(0);

    let total = header_end + content_length;
    while buffer.len() < total {
        let read = stream.read(&mut chunk).await.ok()?;
        if read == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
    let body = buffer[header_end..total].to_vec();

    Some(MockRequest {
        method,
        target,
        headers,
        body,
        received_at: Instant::now(),
    })
}

fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

fn reason_phrase(status: u16) -> &'static str {
    match status {
        200 => "OK",
        204 => "No Content",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        _ => "Error",
    }
}

async fn write_response(stream: &mut TcpStream, status: u16, content_type: &str, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status} {}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        reason_phrase(status),
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).await;
    if !body.is_empty() {
        let _ = stream.write_all(body).await;
    }
    let _ = stream.flush().await;
    let _ = stream.shutdown().await;
}

/// Parsed photo upload captured by the mock Telegram server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockPhoto {
    /// Target Telegram chat id.
    pub chat_id: i64,
    /// Uploaded filename from the multipart `Content-Disposition` header.
    pub filename: String,
    /// MIME type sent for the photo part.
    pub content_type: String,
    /// Uploaded photo bytes.
    pub bytes: Vec<u8>,
    /// Optional caption field.
    pub caption: Option<String>,
    /// Optional parse_mode field.
    pub parse_mode: Option<String>,
}

/// Parsed document upload captured by the mock Telegram server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MockDocument {
    /// Target Telegram chat id.
    pub chat_id: i64,
    /// Uploaded filename from the multipart `Content-Disposition` header.
    pub filename: String,
    /// MIME type sent for the document part.
    pub content_type: String,
    /// Uploaded file bytes.
    pub bytes: Vec<u8>,
    /// Optional caption field.
    pub caption: Option<String>,
    /// Optional parse_mode field.
    pub parse_mode: Option<String>,
}

struct TelegramMockState {
    requests: Vec<MockRequest>,
    successful_messages: Vec<Value>,
    updates: VecDeque<Value>,
    next_message_id: i64,
    get_updates_errors: VecDeque<(u16, String)>,
    send_errors: VecDeque<(u16, String, Option<u64>)>,
    drop_sends: VecDeque<bool>,
    document_errors: VecDeque<(u16, String)>,
    photo_errors: VecDeque<(u16, String)>,
    photo_delays: VecDeque<Duration>,
    draft_errors: VecDeque<(u16, String)>,
    answer_callback_errors: VecDeque<(u16, String)>,
    edit_errors: VecDeque<(u16, String)>,
    set_my_commands_errors: VecDeque<(u16, String)>,
    delete_my_commands_errors: VecDeque<(u16, String)>,
    set_my_commands_delays: VecDeque<Duration>,
    delete_my_commands_delays: VecDeque<Duration>,
    get_file_results: HashMap<String, Value>,
    get_file_errors: VecDeque<(u16, String)>,
    downloads: HashMap<String, Vec<u8>>,
    download_errors: VecDeque<u16>,
}

/// Returns whether a plain-text `sendMessage` body is a switch marker.
pub fn is_switch_marker_text(text: &str) -> bool {
    text.starts_with(crate::dialogue::SWITCH_MARKER_PREFIX)
        && text.ends_with(crate::dialogue::SWITCH_MARKER_SUFFIX)
}

/// Loopback Telegram Bot API mock with ephemeral port and fake token.
pub struct MockTelegram {
    url: Url,
    state: Arc<Mutex<TelegramMockState>>,
    task: JoinHandle<()>,
}

impl Drop for MockTelegram {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockTelegram {
    /// Starts the mock server.
    pub async fn start() -> Self {
        let (listener, url) = bind_loopback().await;
        let state = Arc::new(Mutex::new(TelegramMockState {
            requests: Vec::new(),
            successful_messages: Vec::new(),
            updates: VecDeque::new(),
            next_message_id: 100,
            get_updates_errors: VecDeque::new(),
            send_errors: VecDeque::new(),
            drop_sends: VecDeque::new(),
            document_errors: VecDeque::new(),
            photo_errors: VecDeque::new(),
            photo_delays: VecDeque::new(),
            draft_errors: VecDeque::new(),
            answer_callback_errors: VecDeque::new(),
            edit_errors: VecDeque::new(),
            set_my_commands_errors: VecDeque::new(),
            delete_my_commands_errors: VecDeque::new(),
            set_my_commands_delays: VecDeque::new(),
            delete_my_commands_delays: VecDeque::new(),
            get_file_results: HashMap::new(),
            get_file_errors: VecDeque::new(),
            downloads: HashMap::new(),
            download_errors: VecDeque::new(),
        }));
        let task_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let state = Arc::clone(&task_state);
                tokio::spawn(async move { handle_telegram(stream, state).await });
            }
        });
        Self { url, state, task }
    }

    /// Base URL of the mock Bot API.
    pub fn url(&self) -> Url {
        self.url.clone()
    }

    /// Builds a Telegram client pointed at this mock.
    pub fn client(&self) -> TelegramClient {
        TelegramClient::with_base_url(
            Redacted::new(TEST_TELEGRAM_TOKEN.to_owned()),
            self.url.clone(),
        )
        .expect("build mock Telegram client")
    }

    /// Queues one `getUpdates` result array.
    pub fn push_updates(&self, updates: Value) {
        lock(&self.state).updates.push_back(updates);
    }

    /// Makes the next `getUpdates` call return a Telegram API error.
    pub fn fail_next_get_updates(&self, status: u16, description: &str) {
        lock(&self.state)
            .get_updates_errors
            .push_back((status, description.to_owned()));
    }

    /// Makes the next `sendMessage` call return a Telegram API error.
    pub fn fail_next_send(&self, status: u16, description: &str) {
        lock(&self.state)
            .send_errors
            .push_back((status, description.to_owned(), None));
    }

    /// Makes the next `sendMessage` call return a Telegram API error with an
    /// optional `parameters.retry_after` value.
    pub fn fail_next_send_with_retry_after(
        &self,
        status: u16,
        description: &str,
        retry_after: Option<u64>,
    ) {
        lock(&self.state)
            .send_errors
            .push_back((status, description.to_owned(), retry_after));
    }

    /// Drops the next `sendMessage` connection without an HTTP response.
    pub fn drop_next_send(&self) {
        lock(&self.state).drop_sends.push_back(true);
    }

    /// Makes the next `sendDocument` call return a Telegram API error.
    pub fn fail_next_document(&self, status: u16, description: &str) {
        lock(&self.state)
            .document_errors
            .push_back((status, description.to_owned()));
    }

    /// Makes the next `sendPhoto` call return a Telegram API error.
    pub fn fail_next_photo(&self, status: u16, description: &str) {
        lock(&self.state)
            .photo_errors
            .push_back((status, description.to_owned()));
    }

    /// Delays the next `sendPhoto` response by `delay`.
    pub fn delay_next_photo(&self, delay: Duration) {
        lock(&self.state).photo_delays.push_back(delay);
    }

    /// Makes the next `sendMessageDraft` call return a Telegram API error.
    pub fn fail_next_draft(&self, status: u16, description: &str) {
        lock(&self.state)
            .draft_errors
            .push_back((status, description.to_owned()));
    }

    /// Makes the next `answerCallbackQuery` call return a Telegram API error.
    pub fn fail_next_answer_callback(&self, status: u16, description: &str) {
        lock(&self.state)
            .answer_callback_errors
            .push_back((status, description.to_owned()));
    }

    /// Makes the next `editMessageReplyMarkup` call return a Telegram API error.
    pub fn fail_next_edit(&self, status: u16, description: &str) {
        lock(&self.state)
            .edit_errors
            .push_back((status, description.to_owned()));
    }

    /// Makes the next `setMyCommands` call return a Telegram API error.
    pub fn fail_next_set_my_commands(&self, status: u16, description: &str) {
        lock(&self.state)
            .set_my_commands_errors
            .push_back((status, description.to_owned()));
    }

    /// Makes the next `deleteMyCommands` call return a Telegram API error.
    pub fn fail_next_delete_my_commands(&self, status: u16, description: &str) {
        lock(&self.state)
            .delete_my_commands_errors
            .push_back((status, description.to_owned()));
    }

    /// Delays the next `setMyCommands` response by `delay`.
    pub fn delay_next_set_my_commands(&self, delay: Duration) {
        lock(&self.state).set_my_commands_delays.push_back(delay);
    }

    /// Delays the next `deleteMyCommands` response by `delay`.
    pub fn delay_next_delete_my_commands(&self, delay: Duration) {
        lock(&self.state).delete_my_commands_delays.push_back(delay);
    }

    /// Returns the JSON bodies of all `setMyCommands` calls.
    pub fn set_my_commands_requests(&self) -> Vec<Value> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/setMyCommands")
            .map(|request| request.json())
            .collect()
    }

    /// Returns the JSON bodies of all `deleteMyCommands` calls.
    pub fn delete_my_commands_requests(&self) -> Vec<Value> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/deleteMyCommands")
            .map(|request| request.json())
            .collect()
    }

    /// Configures one successful image file: `getFile` result plus download bytes.
    pub fn set_image_file(&self, file_id: &str, file_path: &str, bytes: Vec<u8>) {
        let mut state = lock(&self.state);
        state.get_file_results.insert(
            file_id.to_owned(),
            json!({ "file_path": file_path, "file_size": bytes.len() }),
        );
        state.downloads.insert(file_path.to_owned(), bytes);
    }

    /// Overrides the raw `getFile` result object for `file_id`.
    pub fn set_get_file_result(&self, file_id: &str, result: Value) {
        lock(&self.state)
            .get_file_results
            .insert(file_id.to_owned(), result);
    }

    /// Registers downloadable bytes for a relative Telegram file path.
    pub fn set_file_download(&self, file_path: &str, bytes: Vec<u8>) {
        lock(&self.state)
            .downloads
            .insert(file_path.to_owned(), bytes);
    }

    /// Makes the next `getFile` call return a Telegram API error.
    pub fn fail_next_get_file(&self, status: u16, description: &str) {
        lock(&self.state)
            .get_file_errors
            .push_back((status, description.to_owned()));
    }

    /// Makes the next file download return the given HTTP error status.
    pub fn fail_next_download(&self, status: u16) {
        lock(&self.state).download_errors.push_back(status);
    }

    /// Returns all captured `getFile` requests.
    pub fn get_file_requests(&self) -> Vec<MockRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/getFile")
            .collect()
    }

    /// Returns all captured Bot API file download requests.
    pub fn file_download_requests(&self) -> Vec<MockRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.path().starts_with("/file/bottest-token/"))
            .collect()
    }

    /// Returns all captured requests, in arrival order.
    pub fn requests(&self) -> Vec<MockRequest> {
        lock(&self.state).requests.clone()
    }

    /// Returns the JSON bodies of all `sendMessage` calls.
    pub fn sent_messages(&self) -> Vec<Value> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/sendMessage")
            .map(|request| request.json())
            .collect()
    }

    /// Returns the JSON bodies of `sendMessage` calls that succeeded.
    pub fn successful_sent_messages(&self) -> Vec<Value> {
        lock(&self.state).successful_messages.clone()
    }

    /// Returns the text of all `sendMessage` calls.
    pub fn sent_texts(&self) -> Vec<String> {
        self.sent_messages()
            .into_iter()
            .filter_map(|body| body.get("text").and_then(Value::as_str).map(str::to_owned))
            .collect()
    }

    /// Returns the JSON bodies of `sendMessage` calls excluding informational
    /// switch markers (used by pre-P1.6 assertions unrelated to markers).
    pub fn sent_non_marker_messages(&self) -> Vec<Value> {
        self.sent_messages()
            .into_iter()
            .filter(|body| {
                body.get("text")
                    .and_then(Value::as_str)
                    .is_none_or(|text| !is_switch_marker_text(text))
            })
            .collect()
    }

    /// Returns the text of `sendMessage` calls excluding switch markers.
    pub fn sent_non_marker_texts(&self) -> Vec<String> {
        self.sent_non_marker_messages()
            .into_iter()
            .filter_map(|body| body.get("text").and_then(Value::as_str).map(str::to_owned))
            .collect()
    }

    /// Returns successful `sendMessage` bodies excluding switch markers.
    pub fn successful_non_marker_messages(&self) -> Vec<Value> {
        self.successful_sent_messages()
            .into_iter()
            .filter(|body| {
                body.get("text")
                    .and_then(Value::as_str)
                    .is_none_or(|text| !is_switch_marker_text(text))
            })
            .collect()
    }

    /// Returns parsed multipart `sendDocument` uploads in arrival order.
    pub fn sent_documents(&self) -> Vec<MockDocument> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/sendDocument")
            .map(|request| parse_document_request(&request))
            .collect()
    }

    /// Returns parsed multipart `sendPhoto` uploads in arrival order.
    pub fn sent_photos(&self) -> Vec<MockPhoto> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/sendPhoto")
            .map(|request| parse_photo_request(&request))
            .collect()
    }

    /// Returns the JSON bodies of all `sendMessageDraft` calls.
    pub fn sent_drafts(&self) -> Vec<Value> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/sendMessageDraft")
            .map(|request| request.json())
            .collect()
    }

    /// Returns the JSON bodies of all `answerCallbackQuery` calls.
    pub fn answer_callback_requests(&self) -> Vec<Value> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/answerCallbackQuery")
            .map(|request| request.json())
            .collect()
    }

    /// Returns the JSON bodies of all `editMessageReplyMarkup` calls.
    pub fn edit_markup_requests(&self) -> Vec<Value> {
        self.requests()
            .into_iter()
            .filter(|request| request.path() == "/bottest-token/editMessageReplyMarkup")
            .map(|request| request.json())
            .collect()
    }

    /// Returns the JSON bodies of all `sendMessage` calls carrying a keyboard.
    pub fn keyboard_messages(&self) -> Vec<Value> {
        self.sent_messages()
            .into_iter()
            .filter(|body| body.get("reply_markup").is_some())
            .collect()
    }

    /// Returns the `reply_markup` of the most recent keyboard message, if any.
    pub fn last_reply_markup(&self) -> Option<Value> {
        self.sent_messages()
            .into_iter()
            .rev()
            .find_map(|body| body.get("reply_markup").cloned())
    }
}

async fn handle_telegram(mut stream: TcpStream, state: Arc<Mutex<TelegramMockState>>) {
    let Some(request) = read_request(&mut stream).await else {
        return;
    };
    let path = request.path().to_owned();
    {
        let mut state = lock(&state);
        state.requests.push(request.clone());
        if request.method == "POST"
            && path == "/bottest-token/sendMessage"
            && state.drop_sends.pop_front().unwrap_or(false)
        {
            drop(state);
            drop(stream);
            return;
        }
    }
    let delay = if request.method == "POST" {
        let mut state = lock(&state);
        match path.as_str() {
            "/bottest-token/setMyCommands" => state.set_my_commands_delays.pop_front(),
            "/bottest-token/deleteMyCommands" => state.delete_my_commands_delays.pop_front(),
            "/bottest-token/sendPhoto" => state.photo_delays.pop_front(),
            _ => None,
        }
    } else {
        None
    };
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    if request.method == "GET" && path.starts_with("/file/bottest-token/") {
        let relative = path.trim_start_matches("/file/bottest-token/").to_owned();
        let (status, bytes) = {
            let mut state = lock(&state);
            if let Some(status) = state.download_errors.pop_front() {
                (status, Vec::new())
            } else if let Some(bytes) = state.downloads.get(&relative).cloned() {
                (200, bytes)
            } else {
                (404, Vec::new())
            }
        };
        write_response(&mut stream, status, "application/octet-stream", &bytes).await;
        return;
    }
    let (status, body) = {
        let mut state = lock(&state);
        let path = path.as_str();
        if request.method == "POST" && path == "/bottest-token/getUpdates" {
            if let Some((status, description)) = state.get_updates_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                let result = state.updates.pop_front().unwrap_or_else(|| json!([]));
                (200, json!({ "ok": true, "result": result }))
            }
        } else if request.method == "POST" && path == "/bottest-token/sendMessage" {
            if let Some((status, description, retry_after)) = state.send_errors.pop_front() {
                let mut body = json!({
                    "ok": false,
                    "error_code": status,
                    "description": description
                });
                if let Some(retry_after) = retry_after {
                    body["parameters"] = json!({ "retry_after": retry_after });
                }
                (status, body)
            } else {
                state.next_message_id += 1;
                state.successful_messages.push(request.json());
                (
                    200,
                    json!({
                        "ok": true,
                        "result": { "message_id": state.next_message_id }
                    }),
                )
            }
        } else if request.method == "POST" && path == "/bottest-token/sendMessageDraft" {
            if let Some((status, description)) = state.draft_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                (200, json!({ "ok": true, "result": true }))
            }
        } else if request.method == "POST" && path == "/bottest-token/sendDocument" {
            if let Some((status, description)) = state.document_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                state.next_message_id += 1;
                (
                    200,
                    json!({
                        "ok": true,
                        "result": { "message_id": state.next_message_id }
                    }),
                )
            }
        } else if request.method == "POST" && path == "/bottest-token/sendPhoto" {
            if let Some((status, description)) = state.photo_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                state.next_message_id += 1;
                (
                    200,
                    json!({
                        "ok": true,
                        "result": { "message_id": state.next_message_id }
                    }),
                )
            }
        } else if request.method == "POST" && path == "/bottest-token/answerCallbackQuery" {
            if let Some((status, description)) = state.answer_callback_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                (200, json!({ "ok": true, "result": true }))
            }
        } else if request.method == "POST" && path == "/bottest-token/getFile" {
            if let Some((status, description)) = state.get_file_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                let file_id = request
                    .json()
                    .get("file_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                match state.get_file_results.get(&file_id).cloned() {
                    Some(result) => (200, json!({ "ok": true, "result": result })),
                    None => (
                        400,
                        json!({
                            "ok": false,
                            "error_code": 400,
                            "description": "Bad Request: invalid file_id"
                        }),
                    ),
                }
            }
        } else if request.method == "POST" && path == "/bottest-token/setMyCommands" {
            if let Some((status, description)) = state.set_my_commands_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                (200, json!({ "ok": true, "result": true }))
            }
        } else if request.method == "POST" && path == "/bottest-token/deleteMyCommands" {
            if let Some((status, description)) = state.delete_my_commands_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                (200, json!({ "ok": true, "result": true }))
            }
        } else if request.method == "POST" && path == "/bottest-token/editMessageReplyMarkup" {
            if let Some((status, description)) = state.edit_errors.pop_front() {
                (
                    status,
                    json!({
                        "ok": false,
                        "error_code": status,
                        "description": description
                    }),
                )
            } else {
                let body = request.json();
                let message_id = body.get("message_id").and_then(Value::as_i64).unwrap_or(0);
                (
                    200,
                    json!({ "ok": true, "result": { "message_id": message_id } }),
                )
            }
        } else {
            (200, json!({ "ok": true, "result": true }))
        }
    };
    write_response(
        &mut stream,
        status,
        "application/json",
        body.to_string().as_bytes(),
    )
    .await;
}

struct MultipartField {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    data: Vec<u8>,
}

fn parse_multipart_fields(request: &MockRequest) -> Vec<MultipartField> {
    let content_type = request.header("content-type").expect("content-type header");
    assert!(
        content_type.starts_with("multipart/form-data"),
        "unexpected Content-Type: {content_type}"
    );
    let boundary = content_type
        .split(';')
        .find_map(|part| part.trim().strip_prefix("boundary="))
        .map(|value| value.trim_matches('"'))
        .expect("multipart boundary");
    let delimiter = format!("--{boundary}");
    let next_delimiter = format!("\r\n--{boundary}");
    let body = &request.body;
    let mut position = 0usize;
    let mut fields = Vec::new();
    loop {
        let start = position
            + find_bytes(&body[position..], delimiter.as_bytes()).expect("multipart boundary");
        let after = start + delimiter.len();
        if body[after..].starts_with(b"--") {
            break;
        }
        assert!(
            body[after..].starts_with(b"\r\n"),
            "malformed multipart boundary"
        );
        let part_start = after + 2;
        let headers_end =
            part_start + find_bytes(&body[part_start..], b"\r\n\r\n").expect("part header end");
        let headers_text =
            std::str::from_utf8(&body[part_start..headers_end]).expect("part headers UTF-8");
        let mut name = None;
        let mut filename = None;
        let mut part_content_type = None;
        for line in headers_text.split("\r\n") {
            let Some((header_name, header_value)) = line.split_once(':') else {
                continue;
            };
            let header_value = header_value.trim();
            if header_name.eq_ignore_ascii_case("content-disposition") {
                for piece in header_value.split(';') {
                    let piece = piece.trim();
                    if let Some(value) = piece.strip_prefix("name=") {
                        name = Some(value.trim_matches('"').to_owned());
                    }
                    if let Some(value) = piece.strip_prefix("filename=") {
                        filename = Some(value.trim_matches('"').to_owned());
                    }
                }
            } else if header_name.eq_ignore_ascii_case("content-type") {
                part_content_type = Some(header_value.to_owned());
            }
        }
        let data_start = headers_end + 4;
        let data_end = data_start
            + find_bytes(&body[data_start..], next_delimiter.as_bytes())
                .expect("next multipart boundary");
        fields.push(MultipartField {
            name: name.expect("multipart field name"),
            filename,
            content_type: part_content_type,
            data: body[data_start..data_end].to_vec(),
        });
        position = data_end;
    }
    fields
}

fn parse_document_request(request: &MockRequest) -> MockDocument {
    let fields = parse_multipart_fields(request);
    let find = |name: &str| fields.iter().find(|field| field.name == name);
    let chat_id = String::from_utf8(find("chat_id").expect("chat_id field").data.clone())
        .expect("chat_id UTF-8")
        .parse::<i64>()
        .expect("chat_id integer");
    let document = find("document").expect("document field");
    let text_field = |name: &str| {
        find(name).map(|field| {
            String::from_utf8(field.data.clone()).unwrap_or_else(|_| panic!("{name} UTF-8"))
        })
    };
    MockDocument {
        chat_id,
        filename: document.filename.clone().expect("document filename"),
        content_type: document
            .content_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_owned()),
        bytes: document.data.clone(),
        caption: text_field("caption"),
        parse_mode: text_field("parse_mode"),
    }
}

fn parse_photo_request(request: &MockRequest) -> MockPhoto {
    let fields = parse_multipart_fields(request);
    let find = |name: &str| fields.iter().find(|field| field.name == name);
    let chat_id = String::from_utf8(find("chat_id").expect("chat_id field").data.clone())
        .expect("chat_id UTF-8")
        .parse::<i64>()
        .expect("chat_id integer");
    let photo = find("photo").expect("photo field");
    let text_field = |name: &str| {
        find(name).map(|field| {
            String::from_utf8(field.data.clone()).unwrap_or_else(|_| panic!("{name} UTF-8"))
        })
    };
    MockPhoto {
        chat_id,
        filename: photo.filename.clone().expect("photo filename"),
        content_type: photo
            .content_type
            .clone()
            .unwrap_or_else(|| "application/octet-stream".to_owned()),
        bytes: photo.data.clone(),
        caption: text_field("caption"),
        parse_mode: text_field("parse_mode"),
    }
}

struct OpencodeMockState {
    requests: Vec<MockRequest>,
    health_status: u16,
    health_body: Value,
    session_create_error: Option<u16>,
    session_list_error: Option<u16>,
    session_get_error: Option<u16>,
    session_get_errors: HashMap<String, u16>,
    session_messages_error: Option<u16>,
    session_messages_errors: HashMap<String, u16>,
    session_messages_delays: HashMap<String, VecDeque<Duration>>,
    force_message_next_cursor: bool,
    sessions: Vec<Value>,
    model_list_error: Option<u16>,
    models: Vec<Value>,
    transcription_status: u16,
    transcription_response: Value,
    transcription_error_message: String,
    session_model_error: Option<u16>,
    prompt_error: Option<u16>,
    interrupt_error: Option<u16>,
    permission_reply_error: Option<u16>,
    form_reply_error: Option<u16>,
    form_cancel_error: Option<u16>,
    messages: HashMap<String, Value>,
    pending_permissions: HashMap<String, Vec<Value>>,
    pending_forms: HashMap<String, Vec<Value>>,
    permission_list_errors: HashMap<String, u16>,
    form_list_errors: HashMap<String, u16>,
    active: Vec<String>,
    active_error: Option<u16>,
    sse_bodies: VecDeque<String>,
    expected_authorization: String,
    next_id: u64,
}

/// Loopback OpenCode 2.7.0 API mock with ephemeral port and Basic auth.
pub struct MockOpencode {
    url: Url,
    state: Arc<Mutex<OpencodeMockState>>,
    task: JoinHandle<()>,
}

impl Drop for MockOpencode {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockOpencode {
    /// Starts the mock server with healthy `/api/info` and ping-pong id
    /// generation.
    pub async fn start() -> Self {
        let (listener, url) = bind_loopback().await;
        let expected_authorization = format!(
            "Basic {}",
            STANDARD.encode(format!("opencode:{TEST_OPENCODE_PASSWORD}"))
        );
        let state = Arc::new(Mutex::new(OpencodeMockState {
            requests: Vec::new(),
            health_status: 200,
            health_body: json!({
                "version": PINNED_OPENCODE_VERSION,
                "pid": 12345,
                "hostname": "mock",
                "urls": [],
                "capabilities": {}
            }),
            session_create_error: None,
            session_list_error: None,
            session_get_error: None,
            session_get_errors: HashMap::new(),
            session_messages_error: None,
            session_messages_errors: HashMap::new(),
            session_messages_delays: HashMap::new(),
            force_message_next_cursor: false,
            sessions: Vec::new(),
            model_list_error: None,
            models: Vec::new(),
            transcription_status: 200,
            transcription_response: json!({ "data": { "text": "MOCK_TRANSCRIPT" } }),
            transcription_error_message: "transcription failed".to_owned(),
            session_model_error: None,
            prompt_error: None,
            interrupt_error: None,
            permission_reply_error: None,
            form_reply_error: None,
            form_cancel_error: None,
            messages: HashMap::new(),
            pending_permissions: HashMap::new(),
            pending_forms: HashMap::new(),
            permission_list_errors: HashMap::new(),
            form_list_errors: HashMap::new(),
            active: Vec::new(),
            active_error: None,
            sse_bodies: VecDeque::new(),
            expected_authorization,
            next_id: 0,
        }));
        let task_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let state = Arc::clone(&task_state);
                tokio::spawn(async move { handle_opencode(stream, state).await });
            }
        });
        Self { url, state, task }
    }

    /// Base URL of the mock OpenCode API.
    pub fn url(&self) -> Url {
        self.url.clone()
    }

    /// Builds an OpenCode client pointed at this mock.
    pub fn client(&self) -> OpencodeClient {
        OpencodeClient::new(
            self.url.clone(),
            Redacted::new(TEST_OPENCODE_PASSWORD.to_owned()),
            Duration::from_secs(2),
        )
        .expect("build mock OpenCode client")
    }

    /// Marks `/api/info` healthy.
    pub fn set_health_ok(&self) {
        lock(&self.state).health_status = 200;
    }

    /// Makes `/api/info` fail with an HTTP error.
    pub fn set_health_error(&self, status: u16) {
        lock(&self.state).health_status = status;
    }

    /// Makes `POST /api/session` fail with an HTTP error.
    pub fn fail_session_create(&self, status: u16) {
        lock(&self.state).session_create_error = Some(status);
    }

    /// Restores successful `POST /api/session`.
    pub fn allow_session_create(&self) {
        lock(&self.state).session_create_error = None;
    }

    /// Replaces sessions returned by `GET /api/session` and `GET /api/session/{id}`.
    pub fn set_sessions(&self, sessions: &[Value]) {
        lock(&self.state).sessions = sessions.to_vec();
    }

    /// Inserts or replaces a session returned by `GET /api/session` and
    /// `GET /api/session/{id}`.
    pub fn put_session(&self, session: Value) {
        let mut state = lock(&self.state);
        let id = session.get("id").cloned().unwrap_or(Value::Null);
        state
            .sessions
            .retain(|existing| existing.get("id") != Some(&id));
        state.sessions.insert(0, session);
    }

    /// Makes `GET /api/session` fail with an HTTP error.
    pub fn fail_session_list(&self, status: u16) {
        lock(&self.state).session_list_error = Some(status);
    }

    /// Restores successful `GET /api/session`.
    pub fn allow_session_list(&self) {
        lock(&self.state).session_list_error = None;
    }

    /// Makes `GET /api/session/{id}` fail with an HTTP error.
    pub fn fail_session_get(&self, status: u16) {
        lock(&self.state).session_get_error = Some(status);
    }

    /// Restores successful `GET /api/session/{id}`.
    pub fn allow_session_get(&self) {
        lock(&self.state).session_get_error = None;
    }

    /// Makes `GET /api/session/{id}` fail only for `session_id`.
    pub fn fail_session_get_for(&self, session_id: &str, status: u16) {
        lock(&self.state)
            .session_get_errors
            .insert(session_id.to_owned(), status);
    }

    /// Clears a per-session `GET /api/session/{id}` failure.
    pub fn allow_session_get_for(&self, session_id: &str) {
        lock(&self.state).session_get_errors.remove(session_id);
    }

    /// Removes one mock session so `GET /api/session/{id}` returns 404.
    pub fn remove_session(&self, session_id: &str) {
        lock(&self.state).sessions.retain(|session| {
            session
                .get("id")
                .and_then(Value::as_str)
                .is_none_or(|id| id != session_id)
        });
    }

    /// Makes all `GET /api/session/{id}/message` calls fail with a status.
    pub fn fail_session_messages(&self, status: u16) {
        lock(&self.state).session_messages_error = Some(status);
    }

    /// Restores successful `GET /api/session/{id}/message`.
    pub fn allow_session_messages(&self) {
        lock(&self.state).session_messages_error = None;
    }

    /// Makes `GET /api/session/{id}/message` fail only for `session_id`.
    pub fn fail_session_messages_for(&self, session_id: &str, status: u16) {
        lock(&self.state)
            .session_messages_errors
            .insert(session_id.to_owned(), status);
    }

    /// Clears a per-session message-list failure.
    pub fn allow_session_messages_for(&self, session_id: &str) {
        lock(&self.state).session_messages_errors.remove(session_id);
    }

    /// Forces paginated message responses to always return a next cursor,
    /// used to verify bounded pagination/origin-lookup cycles.
    pub fn set_force_message_next_cursor(&self, force: bool) {
        lock(&self.state).force_message_next_cursor = force;
    }

    /// Delays the next `GET /api/session/{id}/message` response for `session_id`.
    pub fn delay_next_session_messages(&self, session_id: &str, delay: Duration) {
        lock(&self.state)
            .session_messages_delays
            .entry(session_id.to_owned())
            .or_default()
            .push_back(delay);
    }

    /// Sets the `data` array returned by `GET /api/model`.
    pub fn set_models(&self, models: &[Value]) {
        lock(&self.state).models = models.to_vec();
    }

    /// Makes `GET /api/model` fail with an HTTP error.
    pub fn fail_model_list(&self, status: u16) {
        lock(&self.state).model_list_error = Some(status);
    }

    /// Restores successful `GET /api/model`.
    pub fn allow_model_list(&self) {
        lock(&self.state).model_list_error = None;
    }

    /// Sets the JSON response returned by the experimental transcription endpoint.
    pub fn set_transcription_response(&self, response: Value) {
        let mut state = lock(&self.state);
        state.transcription_status = 200;
        state.transcription_response = response;
    }

    /// Makes the experimental transcription endpoint return an HTTP error.
    pub fn fail_transcription(&self, status: u16) {
        let mut state = lock(&self.state);
        state.transcription_status = status;
        state.transcription_error_message = "transcription failed".to_owned();
    }

    /// Makes the experimental transcription endpoint return an HTTP error with
    /// a caller-provided message (used for redaction assertions).
    pub fn fail_transcription_with_message(&self, status: u16, message: &str) {
        let mut state = lock(&self.state);
        state.transcription_status = status;
        state.transcription_error_message = message.to_owned();
    }

    /// Restores the default successful transcription response.
    pub fn allow_transcription(&self) {
        let mut state = lock(&self.state);
        state.transcription_status = 200;
        state.transcription_response = json!({ "data": { "text": "MOCK_TRANSCRIPT" } });
    }

    /// Returns all experimental transcription requests.
    pub fn transcription_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("POST", |path| {
            path == "/api/experimental/generate/transcription"
        })
    }

    /// Makes `POST /api/session/{id}/model` fail with an HTTP error.
    pub fn fail_session_model(&self, status: u16) {
        lock(&self.state).session_model_error = Some(status);
    }

    /// Restores successful `POST /api/session/{id}/model`.
    pub fn allow_session_model(&self) {
        lock(&self.state).session_model_error = None;
    }

    /// Returns all session list requests.
    pub fn session_list_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("GET", |path| path == "/api/session")
    }

    /// Returns all single-session GET requests.
    pub fn session_get_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("GET", |path| {
            path.starts_with("/api/session/")
                && path != "/api/session/active"
                && !path.ends_with("/message")
        })
    }

    /// Returns all model catalog GET requests.
    pub fn model_list_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("GET", |path| path == "/api/model")
    }

    /// Returns all session model POST requests.
    pub fn session_model_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("POST", |path| {
            path.starts_with("/api/session/") && path.ends_with("/model")
        })
    }

    /// Makes `POST /api/session/{id}/prompt` fail with an HTTP error.
    pub fn fail_prompt(&self, status: u16) {
        lock(&self.state).prompt_error = Some(status);
    }

    /// Restores successful prompts.
    pub fn allow_prompt(&self) {
        lock(&self.state).prompt_error = None;
    }

    /// Makes `POST /api/session/{id}/interrupt` fail with an HTTP error.
    pub fn fail_interrupt(&self, status: u16) {
        lock(&self.state).interrupt_error = Some(status);
    }

    /// Restores successful interrupts.
    pub fn allow_interrupt(&self) {
        lock(&self.state).interrupt_error = None;
    }

    /// Makes `POST /api/session/{id}/permission/{requestID}/reply` fail.
    pub fn fail_permission_reply(&self, status: u16) {
        lock(&self.state).permission_reply_error = Some(status);
    }

    /// Restores successful permission replies.
    pub fn allow_permission_reply(&self) {
        lock(&self.state).permission_reply_error = None;
    }

    /// Makes `POST /api/session/{id}/form/{formID}/reply` fail.
    pub fn fail_form_reply(&self, status: u16) {
        lock(&self.state).form_reply_error = Some(status);
    }

    /// Restores successful form replies.
    pub fn allow_form_reply(&self) {
        lock(&self.state).form_reply_error = None;
    }

    /// Makes `DELETE /api/session/{id}/form/{formID}` fail.
    pub fn fail_form_cancel(&self, status: u16) {
        lock(&self.state).form_cancel_error = Some(status);
    }

    /// Restores successful form cancellations.
    pub fn allow_form_cancel(&self) {
        lock(&self.state).form_cancel_error = None;
    }

    /// Sets the `data` array returned by `GET /api/session/{id}/message`.
    pub fn set_messages(&self, session_id: &str, messages: Value) {
        lock(&self.state)
            .messages
            .insert(session_id.to_owned(), messages);
    }

    /// Sets the session IDs returned by `GET /api/session/active`.
    pub fn set_active_sessions(&self, sessions: &[&str]) {
        lock(&self.state).active = sessions.iter().map(|id| (*id).to_owned()).collect();
    }

    /// Makes `GET /api/session/active` fail with an HTTP error.
    pub fn set_active_error(&self, status: u16) {
        lock(&self.state).active_error = Some(status);
    }

    /// Restores successful `GET /api/session/active`.
    pub fn allow_active_error(&self) {
        lock(&self.state).active_error = None;
    }

    /// Sets the `data` array returned by `GET /api/session/{id}/permission`.
    ///
    /// Unconfigured sessions return 404 so existing tests that do not
    /// configure confirmation lists exercise the reconciliation fail-safe.
    pub fn set_pending_permissions(&self, session_id: &str, permissions: &[Value]) {
        lock(&self.state)
            .pending_permissions
            .insert(session_id.to_owned(), permissions.to_vec());
    }

    /// Sets the `data` array returned by `GET /api/session/{id}/form`.
    pub fn set_pending_forms(&self, session_id: &str, forms: &[Value]) {
        lock(&self.state)
            .pending_forms
            .insert(session_id.to_owned(), forms.to_vec());
    }

    /// Makes `GET /api/session/{id}/permission` fail with an HTTP error.
    pub fn fail_permission_list(&self, session_id: &str, status: u16) {
        lock(&self.state)
            .permission_list_errors
            .insert(session_id.to_owned(), status);
    }

    /// Makes `GET /api/session/{id}/form` fail with an HTTP error.
    pub fn fail_form_list(&self, session_id: &str, status: u16) {
        lock(&self.state)
            .form_list_errors
            .insert(session_id.to_owned(), status);
    }

    /// Appends one raw SSE body to the `/api/event` queue.
    pub fn push_sse_body(&self, body: String) {
        lock(&self.state).sse_bodies.push_back(body);
    }

    /// Appends an SSE response containing the given JSON event envelopes.
    pub fn push_sse_events(&self, events: &[Value]) {
        let mut body = String::new();
        for event in events {
            body.push_str("data: ");
            body.push_str(&event.to_string());
            body.push_str("\n\n");
        }
        lock(&self.state).sse_bodies.push_back(body);
    }

    /// Returns all captured requests, in arrival order.
    pub fn requests(&self) -> Vec<MockRequest> {
        lock(&self.state).requests.clone()
    }

    /// Returns requests matching `method` and a path predicate.
    pub fn requests_matching(
        &self,
        method: &str,
        path_predicate: impl Fn(&str) -> bool,
    ) -> Vec<MockRequest> {
        self.requests()
            .into_iter()
            .filter(|request| request.method == method && path_predicate(request.path()))
            .collect()
    }

    /// Returns all prompt requests.
    pub fn prompt_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("POST", |path| {
            path.starts_with("/api/session/") && path.ends_with("/prompt")
        })
    }

    /// Returns all session creation requests.
    pub fn session_create_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("POST", |path| path == "/api/session")
    }

    /// Returns all interrupt requests.
    pub fn interrupt_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("POST", |path| {
            path.starts_with("/api/session/") && path.ends_with("/interrupt")
        })
    }

    /// Returns all permission reply requests.
    pub fn permission_reply_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("POST", |path| {
            path.starts_with("/api/session/")
                && path.contains("/permission/")
                && path.ends_with("/reply")
        })
    }

    /// Returns all form reply requests.
    pub fn form_reply_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("POST", |path| {
            path.starts_with("/api/session/") && path.contains("/form/") && path.ends_with("/reply")
        })
    }

    /// Returns all form cancel requests.
    pub fn form_cancel_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("DELETE", |path| {
            path.starts_with("/api/session/") && path.contains("/form/")
        })
    }

    /// Returns all event-stream connection requests.
    pub fn event_stream_requests(&self) -> Vec<MockRequest> {
        self.requests_matching("GET", |path| path == "/api/event")
    }
}

fn mock_query_params(target: &str) -> HashMap<String, String> {
    let Some((_, query)) = target.split_once('?') else {
        return HashMap::new();
    };
    Url::parse(&format!("http://127.0.0.1/?{query}"))
        .expect("valid mock request query")
        .query_pairs()
        .into_owned()
        .collect()
}

fn mock_invalid_request(message: &str) -> Value {
    json!({ "_tag": "InvalidRequestError", "message": message })
}

fn mock_invalid_cursor(message: &str) -> Value {
    json!({ "_tag": "InvalidCursorError", "message": message })
}

fn encode_mock_cursor(offset: usize, kind: Option<&str>, order: &str) -> String {
    STANDARD.encode(format!(
        "offset:{offset}|type:{}|order:{order}",
        kind.unwrap_or("-")
    ))
}

fn decode_mock_cursor(cursor: &str) -> Option<(usize, Option<String>, String)> {
    let bytes = STANDARD.decode(cursor).ok()?;
    let text = String::from_utf8(bytes).ok()?;
    let rest = text.strip_prefix("offset:")?;
    let (offset_text, rest) = rest.split_once("|type:")?;
    let (kind_text, order_text) = rest.split_once("|order:")?;
    let offset = offset_text.parse().ok()?;
    let kind = match kind_text {
        "-" => None,
        "user" | "assistant" => Some(kind_text.to_owned()),
        _ => return None,
    };
    let order = match order_text {
        "asc" | "desc" => order_text.to_owned(),
        _ => return None,
    };
    Some((offset, kind, order))
}

fn build_mock_messages_response(
    target: &str,
    messages: &Value,
    force_next_cursor: bool,
) -> Result<Value, Value> {
    let all: Vec<Value> = messages.as_array().cloned().unwrap_or_default();
    if !target.contains('?') {
        return Ok(json!({ "data": all, "cursor": {} }));
    }
    let params = mock_query_params(target);
    let limit = match params.get("limit") {
        Some(value) => match value.parse::<usize>() {
            Ok(0) => return Err(mock_invalid_request("limit must be positive")),
            Ok(limit) if limit <= 200 => limit,
            _ => return Err(mock_invalid_request("limit must be at most 200")),
        },
        None => 200,
    };
    if params.contains_key("cursor") && params.contains_key("order") {
        return Err(mock_invalid_cursor("Cursor cannot be combined with order"));
    }
    let requested_kind = match params.get("type").map(String::as_str) {
        None => None,
        Some("user") => Some("user".to_owned()),
        Some("assistant") => Some("assistant".to_owned()),
        Some(_) => return Err(mock_invalid_request("invalid type")),
    };
    let (offset, kind, order) = match params.get("cursor") {
        Some(cursor) => {
            let (offset, cursor_kind, cursor_order) =
                decode_mock_cursor(cursor).ok_or_else(|| mock_invalid_cursor("invalid cursor"))?;
            if requested_kind != cursor_kind {
                return Err(mock_invalid_cursor(
                    "type must stay the same when following a cursor",
                ));
            }
            (offset, cursor_kind, cursor_order)
        }
        None => {
            let order = match params.get("order").map(String::as_str) {
                None | Some("desc") => "desc",
                Some("asc") => "asc",
                Some(_) => return Err(mock_invalid_request("invalid order")),
            };
            (0, requested_kind, order.to_owned())
        }
    };
    if offset > all.len() {
        return Err(mock_invalid_cursor("cursor out of range"));
    }
    let mut ordered = all;
    if order == "asc" {
        ordered.reverse();
    }
    let slice = &ordered[offset..];
    let mut page = Vec::new();
    let mut next_offset = None;
    for (index, message) in slice.iter().enumerate() {
        let message_type = message
            .get("type")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(kind) = kind.as_deref()
            && message_type != kind
        {
            continue;
        }
        page.push(message.clone());
        if page.len() == limit {
            let end = offset + index + 1;
            if end < ordered.len() {
                next_offset = Some(end);
            }
            break;
        }
    }
    let cursor = if force_next_cursor {
        json!({
            "previous": null,
            "next": encode_mock_cursor(offset, kind.as_deref(), &order)
        })
    } else {
        match next_offset {
            Some(next) => json!({
                "previous": null,
                "next": encode_mock_cursor(next, kind.as_deref(), &order)
            }),
            None => json!({ "previous": null, "next": null }),
        }
    };
    Ok(json!({ "data": page, "cursor": cursor }))
}

async fn handle_opencode(mut stream: TcpStream, state: Arc<Mutex<OpencodeMockState>>) {
    let Some(request) = read_request(&mut stream).await else {
        return;
    };
    {
        let mut state = lock(&state);
        state.requests.push(request.clone());
    }
    let delay = {
        let mut state = lock(&state);
        let segments: Vec<&str> = request.path().trim_start_matches('/').split('/').collect();
        match (request.method.as_str(), segments.as_slice()) {
            ("GET", ["api", "session", session_id, "message"]) => state
                .session_messages_delays
                .get_mut(*session_id)
                .and_then(VecDeque::pop_front),
            _ => None,
        }
    };
    if let Some(delay) = delay {
        tokio::time::sleep(delay).await;
    }
    let (status, content_type, body): (u16, &'static str, Vec<u8>) = {
        let mut state = lock(&state);
        let path = request.path().to_owned();
        let authorization = request.header("authorization").unwrap_or_default();
        if path.starts_with("/api/") && authorization != state.expected_authorization {
            (
                401,
                "application/json",
                json!({
                    "_tag": "UnauthorizedError",
                    "message": "Authentication required"
                })
                .to_string()
                .into_bytes(),
            )
        } else {
            let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
            match (request.method.as_str(), segments.as_slice()) {
                ("GET", ["api", "info"]) => {
                    if state.health_status == 200 {
                        (
                            200,
                            "application/json",
                            state.health_body.to_string().into_bytes(),
                        )
                    } else {
                        (
                            state.health_status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "health check failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    }
                }
                ("POST", ["api", "session"]) => {
                    if let Some(status) = state.session_create_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "session creation failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        let payload = request.json();
                        let id = payload
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|id| !id.is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| {
                                state.next_id += 1;
                                format!("ses_mock_{}", state.next_id)
                            });
                        let response = json!({
                            "data": {
                                "id": id,
                                "title": payload.get("title").cloned().unwrap_or(Value::Null),
                                "location": payload.get("location").cloned().unwrap_or(Value::Null),
                                "time": { "created": 1, "updated": 1 }
                            }
                        });
                        let session = response["data"].clone();
                        state
                            .sessions
                            .retain(|existing| existing.get("id") != session.get("id"));
                        state.sessions.insert(0, session);
                        (200, "application/json", response.to_string().into_bytes())
                    }
                }
                (
                    "POST",
                    [
                        "api",
                        "session",
                        _session_id,
                        "permission",
                        _request_id,
                        "reply",
                    ],
                ) => {
                    if let Some(status) = state.permission_reply_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "permission reply failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        (204, "application/json", Vec::new())
                    }
                }
                ("POST", ["api", "session", _session_id, "form", _form_id, "reply"]) => {
                    if let Some(status) = state.form_reply_error {
                        let (tag, message) = if status == 409 {
                            (
                                "FormAlreadySettledError",
                                "Form already settled: frm_test_001",
                            )
                        } else {
                            ("InternalError", "form reply failed")
                        };
                        (
                            status,
                            "application/json",
                            json!({ "_tag": tag, "message": message })
                                .to_string()
                                .into_bytes(),
                        )
                    } else {
                        (204, "application/json", Vec::new())
                    }
                }
                ("DELETE", ["api", "session", _session_id, "form", _form_id]) => {
                    if let Some(status) = state.form_cancel_error {
                        let (tag, message) = if status == 409 {
                            (
                                "FormAlreadySettledError",
                                "Form already settled: frm_test_001",
                            )
                        } else {
                            ("InternalError", "form cancel failed")
                        };
                        (
                            status,
                            "application/json",
                            json!({ "_tag": tag, "message": message })
                                .to_string()
                                .into_bytes(),
                        )
                    } else {
                        (204, "application/json", Vec::new())
                    }
                }
                ("POST", ["api", "session", _session_id, "interrupt"]) => {
                    if let Some(status) = state.interrupt_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "interrupt failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        (
                            200,
                            "application/json",
                            json!({ "interrupted": true }).to_string().into_bytes(),
                        )
                    }
                }
                ("POST", ["api", "session", session_id, "prompt"]) => {
                    let session_id = *session_id;
                    if let Some(status) = state.prompt_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "prompt failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        let payload = request.json();
                        let id = payload
                            .get("id")
                            .and_then(Value::as_str)
                            .filter(|id| !id.is_empty())
                            .map(str::to_owned)
                            .unwrap_or_else(|| {
                                state.next_id += 1;
                                format!("msg_mock_{}", state.next_id)
                            });
                        let response = json!({
                            "data": {
                                "id": id,
                                "sessionID": session_id,
                                "type": "user",
                                "payload": {
                                    "text": payload.get("text").cloned().unwrap_or(Value::Null)
                                },
                                "delivery": payload.get("delivery").cloned().unwrap_or(Value::Null)
                            }
                        });
                        (200, "application/json", response.to_string().into_bytes())
                    }
                }
                ("POST", ["api", "experimental", "generate", "transcription"]) => {
                    if state.transcription_status == 200 {
                        (
                            200,
                            "application/json",
                            state.transcription_response.to_string().into_bytes(),
                        )
                    } else {
                        (
                            state.transcription_status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": state.transcription_error_message.clone()
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    }
                }
                ("GET", ["api", "model"]) => {
                    if let Some(status) = state.model_list_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "model listing failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        let response = json!({
                            "location": {},
                            "data": state.models
                        });
                        (200, "application/json", response.to_string().into_bytes())
                    }
                }
                ("POST", ["api", "session", session_id, "model"]) => {
                    let session_id = *session_id;
                    if let Some(status) = state.session_model_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "session model update failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        let payload = request.json();
                        let model = payload.get("model").cloned().unwrap_or(Value::Null);
                        if let Some(session) = state.sessions.iter_mut().find(|session| {
                            session.get("id").and_then(Value::as_str) == Some(session_id)
                        }) && let Some(object) = session.as_object_mut()
                        {
                            object.insert("model".to_owned(), model);
                        }
                        (204, "application/json", Vec::new())
                    }
                }
                ("GET", ["api", "session"]) => {
                    if let Some(status) = state.session_list_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "session list failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        let response = json!({
                            "data": state.sessions,
                            "cursor": { "previous": null, "next": null }
                        });
                        (200, "application/json", response.to_string().into_bytes())
                    }
                }
                ("GET", ["api", "session", "active"]) => {
                    if let Some(status) = state.active_error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "active sessions failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        let mut data = serde_json::Map::new();
                        for session_id in &state.active {
                            data.insert(session_id.clone(), json!({ "type": "running" }));
                        }
                        let response = json!({ "data": Value::Object(data) });
                        (200, "application/json", response.to_string().into_bytes())
                    }
                }
                ("GET", ["api", "session", session_id]) => {
                    let session_id = *session_id;
                    let error = state
                        .session_get_errors
                        .get(session_id)
                        .copied()
                        .or(state.session_get_error);
                    if let Some(status) = error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "session lookup failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else if let Some(session) = state.sessions.iter().find(|session| {
                        session.get("id").and_then(Value::as_str) == Some(session_id)
                    }) {
                        let response = json!({ "data": session });
                        (200, "application/json", response.to_string().into_bytes())
                    } else {
                        (
                            404,
                            "application/json",
                            json!({
                                "_tag": "SessionNotFoundError",
                                "message": "session not found"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    }
                }
                ("GET", ["api", "session", session_id, "message"]) => {
                    let session_id = *session_id;
                    let error = state
                        .session_messages_errors
                        .get(session_id)
                        .copied()
                        .or(state.session_messages_error);
                    if let Some(status) = error {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "messages fetch failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else {
                        let messages = state
                            .messages
                            .get(session_id)
                            .cloned()
                            .unwrap_or_else(|| json!([]));
                        match build_mock_messages_response(
                            &request.target,
                            &messages,
                            state.force_message_next_cursor,
                        ) {
                            Ok(response) => {
                                (200, "application/json", response.to_string().into_bytes())
                            }
                            Err(error) => (400, "application/json", error.to_string().into_bytes()),
                        }
                    }
                }
                ("GET", ["api", "session", session_id, "permission"]) => {
                    let session_id = *session_id;
                    if let Some(status) = state.permission_list_errors.get(session_id).copied() {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "permission list failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else if let Some(permissions) =
                        state.pending_permissions.get(session_id).cloned()
                    {
                        let response = json!({ "data": permissions });
                        (200, "application/json", response.to_string().into_bytes())
                    } else {
                        (
                            404,
                            "application/json",
                            json!({
                                "_tag": "NotFoundError",
                                "message": "unknown mock route"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    }
                }
                ("GET", ["api", "session", session_id, "form"]) => {
                    let session_id = *session_id;
                    if let Some(status) = state.form_list_errors.get(session_id).copied() {
                        (
                            status,
                            "application/json",
                            json!({
                                "_tag": "InternalError",
                                "message": "form list failed"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    } else if let Some(forms) = state.pending_forms.get(session_id).cloned() {
                        let response = json!({ "data": forms });
                        (200, "application/json", response.to_string().into_bytes())
                    } else {
                        (
                            404,
                            "application/json",
                            json!({
                                "_tag": "NotFoundError",
                                "message": "unknown mock route"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    }
                }
                ("GET", ["api", "event"]) => {
                    if let Some(sse_body) = state.sse_bodies.pop_front() {
                        (200, "text/event-stream", sse_body.into_bytes())
                    } else {
                        (
                            503,
                            "application/json",
                            json!({
                                "_tag": "ServiceUnavailableError",
                                "message": "no scripted event stream"
                            })
                            .to_string()
                            .into_bytes(),
                        )
                    }
                }
                _ => (
                    404,
                    "application/json",
                    json!({
                        "_tag": "NotFoundError",
                        "message": "unknown mock route"
                    })
                    .to_string()
                    .into_bytes(),
                ),
            }
        }
    };
    write_response(&mut stream, status, content_type, &body).await;
}

/// Loads the `messages-text.json` data array with its user message ID
/// rewritten to `prompt_id` so it matches a run's client prompt ID.
pub fn success_messages_for_prompt(prompt_id: &str) -> Value {
    let mut messages = fixture_json("messages-text.json")["data"].clone();
    for message in messages.as_array_mut().expect("messages array") {
        if message.get("type").and_then(Value::as_str) == Some("user") {
            message["id"] = json!(prompt_id);
        }
    }
    messages
}

/// Loads a JSON fixture from the pinned OpenCode 2.7.0 API spike.
pub fn fixture_json(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/spikes/2026-12-29-opencode-v2.7.0-api/fixtures")
        .join(name);
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("read fixture {}: {error}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("parse fixture {name}: {error}"))
}

/// Drain currently due outbox rows with deterministic jitter for tests.
pub async fn drain_outbox_at(dialogue: &Arc<Dialogue>, now_ms: i64) -> OutboxProcessReport {
    OutboxWorker::new(Arc::clone(dialogue))
        .with_fixed_jitter(0.5)
        .process_due_at(now_ms)
        .await
        .expect("process outbox")
}

/// Drain currently due outbox rows using the current wall clock.
pub async fn drain_outbox(dialogue: &Arc<Dialogue>) -> OutboxProcessReport {
    drain_outbox_at(dialogue, unix_ms_now()).await
}

/// Polls `predicate` until it returns `true` or the timeout elapses.
pub async fn wait_for(timeout: Duration, mut predicate: impl FnMut() -> bool) {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if predicate() {
            return;
        }
        if tokio::time::Instant::now() >= deadline {
            panic!("condition was not satisfied within {timeout:?}");
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}
