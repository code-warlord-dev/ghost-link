use std::future::Future;
use std::time::Duration;

use ghost_link_core::{
    CallbackQueryUpdate, ChatKind, MessageUpdate, Redacted, StoppedGenerationUpdate,
};
use ghost_link_tg::{
    BotCommand, DraftOptions, InlineButton, MAX_RETRY_AFTER_SECS, TelegramClient, TelegramError,
    Update, Url,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const TEST_TOKEN: &str = "test-token";
const OWNER_ID: u64 = 123_456_789;
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

struct MockResponse {
    status: u16,
    content_type: &'static str,
    body: String,
}

impl MockResponse {
    fn ok(result: Value) -> Self {
        Self::json(200, json!({ "ok": true, "result": result }))
    }

    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: body.to_string(),
        }
    }

    fn raw(status: u16, content_type: &'static str, body: &str) -> Self {
        Self {
            status,
            content_type,
            body: body.to_owned(),
        }
    }
}

struct CapturedRequest {
    method: String,
    target: String,
    content_type: Option<String>,
    body: Value,
    raw_body: Vec<u8>,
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

            let head = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                response.status,
                reason_phrase(response.status),
                response.content_type,
                response.body.len()
            );
            stream
                .write_all(head.as_bytes())
                .await
                .expect("write mock response head");
            stream
                .write_all(response.body.as_bytes())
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
    let mut content_type = None;
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            let value = value.trim();
            if name.eq_ignore_ascii_case("content-length") {
                content_length = value.parse().expect("valid Content-Length");
            } else if name.eq_ignore_ascii_case("content-type") {
                content_type = Some(value.to_owned());
            }
        }
    }

    let total = header_end + content_length;
    while buffer.len() < total {
        let read = stream.read(&mut chunk).await.expect("read request body");
        assert!(read > 0, "connection closed before request body");
        buffer.extend_from_slice(&chunk[..read]);
    }
    let raw_body = buffer[header_end..total].to_vec();
    let is_json = content_type
        .as_deref()
        .is_some_and(|value| value.starts_with("application/json"));
    let body = if content_length == 0 || !is_json {
        Value::Null
    } else {
        serde_json::from_slice(&raw_body).expect("JSON request body")
    };

    CapturedRequest {
        method,
        target,
        content_type,
        body,
        raw_body,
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
        401 => "Unauthorized",
        409 => "Conflict",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Error",
    }
}

fn test_client(base_url: Url) -> TelegramClient {
    TelegramClient::with_base_url(Redacted::new(TEST_TOKEN.to_owned()), base_url)
        .expect("build test client")
}

fn test_token() -> Redacted<String> {
    Redacted::new(TEST_TOKEN.to_owned())
}

async fn await_call<F: Future>(future: F) -> F::Output {
    tokio::time::timeout(CALL_TIMEOUT, future)
        .await
        .expect("client call timed out")
}

async fn finish_mock(server: JoinHandle<Vec<CapturedRequest>>) -> Vec<CapturedRequest> {
    tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("mock server timed out")
        .expect("mock server task panicked")
}

fn assert_json_post(request: &CapturedRequest, method: &str) {
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, format!("/bottest-token/{method}"));
    let content_type = request.content_type.as_deref().unwrap_or_default();
    assert!(
        content_type.starts_with("application/json"),
        "unexpected Content-Type: {content_type}"
    );
}

fn assert_error_is_sanitized(error: &TelegramError, extra_secrets: &[&str]) {
    let display = format!("{error}");
    let debug = format!("{error:?}");
    for rendered in [&display, &debug] {
        assert!(!rendered.contains(TEST_TOKEN), "token leaked: {rendered}");
        for secret in extra_secrets {
            assert!(!rendered.contains(secret), "secret leaked: {rendered}");
        }
    }
}

#[derive(Debug)]
struct MultipartPart {
    name: String,
    filename: Option<String>,
    content_type: Option<String>,
    data: Vec<u8>,
}

fn parse_multipart(request: &CapturedRequest) -> Vec<MultipartPart> {
    let content_type = request.content_type.as_deref().expect("content type");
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
    let body = &request.raw_body;
    let mut position = 0usize;
    let mut parts = Vec::new();
    loop {
        let start = position
            + find_bytes(&body[position..], delimiter.as_bytes())
                .expect("multipart boundary present");
        let after = start + delimiter.len();
        if body[after..].starts_with(b"--") {
            break;
        }
        assert!(
            body[after..].starts_with(b"\r\n"),
            "malformed boundary line"
        );
        let part_start = after + 2;
        let headers_end =
            part_start + find_bytes(&body[part_start..], b"\r\n\r\n").expect("part headers end");
        let headers_text =
            std::str::from_utf8(&body[part_start..headers_end]).expect("part headers");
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
        parts.push(MultipartPart {
            name: name.expect("part name"),
            filename,
            content_type: part_content_type,
            data: body[data_start..data_end].to_vec(),
        });
        position = data_end;
    }
    parts
}

fn part<'a>(parts: &'a [MultipartPart], name: &str) -> &'a MultipartPart {
    parts
        .iter()
        .find(|part| part.name == name)
        .unwrap_or_else(|| panic!("missing multipart field {name}"))
}

fn part_text(parts: &[MultipartPart], name: &str) -> String {
    String::from_utf8(part(parts, name).data.clone()).expect("UTF-8 multipart field")
}

#[tokio::test]
async fn delete_webhook_posts_empty_json_object_and_parses_result() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(Value::Bool(true))]).await;
    let client = test_client(base_url);

    let result = await_call(client.delete_webhook())
        .await
        .expect("deleteWebhook should succeed");
    assert!(result);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "deleteWebhook");
    assert_eq!(requests[0].body, json!({}));
}

#[tokio::test]
async fn set_my_commands_serializes_commands() {
    let commands = BotCommand::default_commands();
    let names: Vec<&str> = commands
        .iter()
        .map(|command| command.command.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "start", "help", "projects", "project", "new", "sessions", "resume", "models", "model",
            "variant", "status", "cancel"
        ]
    );
    assert!(
        commands
            .iter()
            .all(|command| !command.description.is_empty())
    );

    let (base_url, server) = start_mock(vec![MockResponse::ok(Value::Bool(true))]).await;
    let client = test_client(base_url);

    let result = await_call(client.set_my_commands(&commands))
        .await
        .expect("setMyCommands should succeed");
    assert!(result);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "setMyCommands");
    assert_eq!(requests[0].body, json!({ "commands": commands }));
}

#[tokio::test]
async fn get_updates_without_offset_parses_messages_and_unsupported_updates() {
    let allowed_updates = ["message", "callback_query", "stopped_message_generation"];
    let wire_result = json!([
        {
            "update_id": 101,
            "message": {
                "message_id": 1,
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": 123_456_789, "first_name": "Owner", "type": "private" },
                "date": 1_767_000_000,
                "text": "/start"
            }
        },
        {
            "update_id": 102,
            "message": {
                "message_id": 2,
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": -123_456, "title": "Group", "type": "group" },
                "date": 1_767_000_001,
                "text": "hello group"
            }
        },
        {
            "update_id": 103,
            "message": {
                "message_id": 3,
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": -1_001_234_567_890_i64, "title": "Supergroup", "type": "supergroup" },
                "date": 1_767_000_002,
                "text": "hello supergroup"
            }
        },
        {
            "update_id": 104,
            "message": {
                "message_id": 4,
                "chat": { "id": -1_009_999_999_i64, "title": "Channel", "type": "channel" },
                "date": 1_767_000_003,
                "text": "channel post"
            }
        },
        {
            "update_id": 105,
            "message": {
                "message_id": 5,
                "chat": { "id": 123_456_789, "type": "private" },
                "date": 1_767_000_004,
                "text": "/start"
            }
        },
        {
            "update_id": 106,
            "message": {
                "message_id": 6,
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": 42, "type": "mystery" },
                "date": 1_767_000_005,
                "text": "unknown chat kind"
            }
        },
        {
            "update_id": 107,
            "message": {
                "message_id": 7,
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "chat": { "id": 123_456_789, "type": "private" },
                "date": 1_767_000_006,
                "photo": [{ "file_id": "fake-photo" }]
            }
        },
        {
            "update_id": 108,
            "callback_query": {
                "id": "callback-1",
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "chat_instance": "instance",
                "data": "confirm"
            }
        },
        {
            "update_id": 109,
            "stopped_message_generation": {
                "chat": { "id": 123_456_789, "type": "private" },
                "draft_id": 7
            }
        },
        {
            "update_id": 110,
            "edited_message": {
                "message_id": 1,
                "chat": { "id": 123_456_789, "type": "private" },
                "date": 1_767_000_007,
                "text": "edited"
            }
        },
        {
            "update_id": 111,
            "some_future_update": { "value": 1 }
        }
    ]);
    let (base_url, server) = start_mock(vec![MockResponse::ok(wire_result)]).await;
    let client = test_client(base_url);

    let updates = await_call(client.get_updates(None, 30, &allowed_updates))
        .await
        .expect("getUpdates should succeed");

    assert_eq!(
        updates,
        vec![
            Update::Message(MessageUpdate {
                update_id: 101,
                from_id: Some(OWNER_ID),
                chat_id: 123_456_789,
                chat_kind: ChatKind::Private,
                text: Some("/start".to_owned()),
                message_date: 1_767_000_000,
            }),
            Update::Message(MessageUpdate {
                update_id: 102,
                from_id: Some(OWNER_ID),
                chat_id: -123_456,
                chat_kind: ChatKind::Group,
                text: Some("hello group".to_owned()),
                message_date: 1_767_000_001,
            }),
            Update::Message(MessageUpdate {
                update_id: 103,
                from_id: Some(OWNER_ID),
                chat_id: -1_001_234_567_890,
                chat_kind: ChatKind::Supergroup,
                text: Some("hello supergroup".to_owned()),
                message_date: 1_767_000_002,
            }),
            Update::Message(MessageUpdate {
                update_id: 104,
                from_id: None,
                chat_id: -1_009_999_999,
                chat_kind: ChatKind::Channel,
                text: Some("channel post".to_owned()),
                message_date: 1_767_000_003,
            }),
            Update::Message(MessageUpdate {
                update_id: 105,
                from_id: None,
                chat_id: 123_456_789,
                chat_kind: ChatKind::Private,
                text: Some("/start".to_owned()),
                message_date: 1_767_000_004,
            }),
            Update::Message(MessageUpdate {
                update_id: 106,
                from_id: Some(OWNER_ID),
                chat_id: 42,
                chat_kind: ChatKind::Unknown,
                text: Some("unknown chat kind".to_owned()),
                message_date: 1_767_000_005,
            }),
            Update::Message(MessageUpdate {
                update_id: 107,
                from_id: Some(OWNER_ID),
                chat_id: 123_456_789,
                chat_kind: ChatKind::Private,
                text: None,
                message_date: 1_767_000_006,
            }),
            Update::CallbackQuery(CallbackQueryUpdate {
                update_id: 108,
                callback_query_id: "callback-1".to_owned(),
                from_id: Some(OWNER_ID),
                chat_id: None,
                message_id: None,
                chat_kind: None,
                data: Some("confirm".to_owned()),
            }),
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 109,
                chat_id: Some(123_456_789),
                chat_kind: Some(ChatKind::Private),
                draft_id: Some(7),
                message_thread_id: None,
            }),
            Update::Unsupported { update_id: 110 },
            Update::Unsupported { update_id: 111 },
        ]
    );

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "getUpdates");
    assert_eq!(requests[0].body["timeout"], json!(30));
    assert_eq!(
        requests[0].body["allowed_updates"],
        json!(["message", "callback_query", "stopped_message_generation"])
    );
    let body = requests[0].body.as_object().expect("JSON object body");
    assert!(!body.contains_key("offset"));
    assert_eq!(body.len(), 2);
}

#[tokio::test]
async fn get_updates_parses_callback_query_shapes_and_skips_missing_id() {
    let wire_result = json!([
        {
            "update_id": 201,
            "callback_query": {
                "id": "callback-with-message",
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "message": {
                    "message_id": 42,
                    "chat": { "id": 123_456_789, "type": "private" },
                    "date": 1_767_000_000
                },
                "chat_instance": "instance",
                "data": "q:0123456789abcdef0123456789abcdef"
            }
        },
        {
            "update_id": 202,
            "callback_query": {
                "id": "callback-missing-from",
                "message": {
                    "message_id": 43,
                    "chat": { "id": -100_123, "type": "group" }
                },
                "data": "x:0123456789abcdef"
            }
        },
        {
            "update_id": 203,
            "callback_query": {
                "id": "callback-missing-data",
                "from": { "id": OWNER_ID },
                "message": {
                    "message_id": 44,
                    "chat": { "id": 123_456_789, "type": "private" }
                }
            }
        },
        {
            "update_id": 204,
            "callback_query": {
                "from": { "id": OWNER_ID },
                "message": {
                    "message_id": 45,
                    "chat": { "id": 123_456_789, "type": "private" }
                },
                "data": "q:0123456789abcdef"
            }
        }
    ]);
    let (base_url, server) = start_mock(vec![MockResponse::ok(wire_result)]).await;
    let client = test_client(base_url);

    let updates = await_call(client.get_updates(None, 0, &["callback_query"]))
        .await
        .expect("getUpdates should parse callbacks");

    assert_eq!(
        updates,
        vec![
            Update::CallbackQuery(CallbackQueryUpdate {
                update_id: 201,
                callback_query_id: "callback-with-message".to_owned(),
                from_id: Some(OWNER_ID),
                chat_id: Some(123_456_789),
                message_id: Some(42),
                chat_kind: Some(ChatKind::Private),
                data: Some("q:0123456789abcdef0123456789abcdef".to_owned()),
            }),
            Update::CallbackQuery(CallbackQueryUpdate {
                update_id: 202,
                callback_query_id: "callback-missing-from".to_owned(),
                from_id: None,
                chat_id: Some(-100_123),
                message_id: Some(43),
                chat_kind: Some(ChatKind::Group),
                data: Some("x:0123456789abcdef".to_owned()),
            }),
            Update::CallbackQuery(CallbackQueryUpdate {
                update_id: 203,
                callback_query_id: "callback-missing-data".to_owned(),
                from_id: Some(OWNER_ID),
                chat_id: Some(123_456_789),
                message_id: Some(44),
                chat_kind: Some(ChatKind::Private),
                data: None,
            }),
            Update::Unsupported { update_id: 204 },
        ]
    );
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn get_updates_parses_stopped_generation_tolerantly_without_raw_payloads() {
    let wire_result = json!([
        {
            "update_id": 301,
            "stopped_message_generation": {
                "chat": {
                    "id": 123_456_789,
                    "type": "private",
                    "first_name": "Owner",
                    "username": "owner_username",
                    "extra": { "ignored": true }
                },
                "message_thread_id": 55,
                "draft_id": 7,
                "from": { "id": 987_654_321 },
                "extra": "SECRET_RAW_UPDATE"
            }
        },
        {
            "update_id": 302,
            "stopped_message_generation": {
                "chat": { "id": -100_123_456_789_i64, "type": "supergroup", "title": "Group" },
                "draft_id": 3
            }
        },
        {
            "update_id": 303,
            "stopped_message_generation": {
                "chat": { "id": 123_456_789, "type": "channel" },
                "draft_id": 3
            }
        },
        {
            "update_id": 304,
            "stopped_message_generation": {
                "chat": { "id": 123_456_789, "type": "private" }
            }
        },
        {
            "update_id": 305,
            "stopped_message_generation": {
                "chat": { "id": 123_456_789, "type": "private" },
                "draft_id": 0
            }
        },
        {
            "update_id": 306,
            "stopped_message_generation": {
                "draft_id": 9
            }
        },
        {
            "update_id": 307,
            "stopped_message_generation": {
                "chat": { "id": 123_456_789, "type": "private" },
                "draft_id": -4,
                "message_thread_id": 0
            }
        },
        {
            "update_id": 308,
            "stopped_message_generation": "malformed SECRET_STOPPED_PAYLOAD"
        },
        {
            "update_id": 309,
            "stopped_message_generation": {
                "chat": { "id": "not-a-number", "type": "private" },
                "draft_id": "also-not-a-number"
            }
        }
    ]);
    let (base_url, server) = start_mock(vec![MockResponse::ok(wire_result)]).await;
    let client = test_client(base_url);

    let updates = await_call(client.get_updates(None, 0, &["stopped_message_generation"]))
        .await
        .expect("getUpdates should parse stopped-generation updates");
    assert_eq!(
        updates,
        vec![
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 301,
                chat_id: Some(123_456_789),
                chat_kind: Some(ChatKind::Private),
                draft_id: Some(7),
                message_thread_id: Some(55),
            }),
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 302,
                chat_id: Some(-100_123_456_789),
                chat_kind: Some(ChatKind::Supergroup),
                draft_id: Some(3),
                message_thread_id: None,
            }),
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 303,
                chat_id: Some(123_456_789),
                chat_kind: Some(ChatKind::Channel),
                draft_id: Some(3),
                message_thread_id: None,
            }),
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 304,
                chat_id: Some(123_456_789),
                chat_kind: Some(ChatKind::Private),
                draft_id: None,
                message_thread_id: None,
            }),
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 305,
                chat_id: Some(123_456_789),
                chat_kind: Some(ChatKind::Private),
                draft_id: Some(0),
                message_thread_id: None,
            }),
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 306,
                chat_id: None,
                chat_kind: None,
                draft_id: Some(9),
                message_thread_id: None,
            }),
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 307,
                chat_id: Some(123_456_789),
                chat_kind: Some(ChatKind::Private),
                draft_id: Some(-4),
                message_thread_id: None,
            }),
            Update::Unsupported { update_id: 308 },
            Update::StoppedMessageGeneration(StoppedGenerationUpdate {
                update_id: 309,
                chat_id: None,
                chat_kind: Some(ChatKind::Private),
                draft_id: None,
                message_thread_id: None,
            }),
        ]
    );

    for update in &updates {
        let debug = format!("{update:?}");
        assert!(!debug.contains("SECRET_RAW_UPDATE"), "{debug}");
        assert!(!debug.contains("SECRET_STOPPED_PAYLOAD"), "{debug}");
        assert!(!debug.contains("owner_username"), "{debug}");
    }
    assert!(finish_mock(server).await.len() == 1);
}

#[tokio::test]
async fn malformed_callback_query_does_not_echo_payload_or_token() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(json!([
        {
            "update_id": 210,
            "callback_query": {
                "id": "callback-bad-message",
                "from": { "id": OWNER_ID },
                "message": "sensitive callback payload",
                "data": "q:0123456789abcdef"
            }
        }
    ]))])
    .await;
    let base_url_text = base_url.as_str().to_owned();
    let client = test_client(base_url);

    let error = await_call(client.get_updates(None, 0, &["callback_query"]))
        .await
        .expect_err("malformed callback message must fail");
    assert!(matches!(error, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&error, &[&base_url_text, "sensitive callback payload"]);
    assert!(finish_mock(server).await.len() == 1);
}

#[tokio::test]
async fn send_message_with_keyboard_serializes_inline_keyboard() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(json!({ "message_id": 51 }))]).await;
    let client = test_client(base_url);
    let buttons = vec![
        vec![InlineButton::new("Queue", "q:0123456789abcdef")],
        vec![InlineButton::new(
            "Interrupt and send",
            "x:0123456789abcdef",
        )],
    ];

    await_call(client.send_message_with_keyboard(123_456_789, "Choose", &buttons))
        .await
        .expect("sendMessage with keyboard should succeed");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "sendMessage");
    assert_eq!(
        requests[0].body,
        json!({
            "chat_id": 123_456_789,
            "text": "Choose",
            "reply_markup": {
                "inline_keyboard": [
                    [{ "text": "Queue", "callback_data": "q:0123456789abcdef" }],
                    [{ "text": "Interrupt and send", "callback_data": "x:0123456789abcdef" }]
                ]
            }
        })
    );
}

#[tokio::test]
async fn send_message_with_keyboard_api_error_is_sanitized() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        400,
        json!({
            "ok": false,
            "error_code": 400,
            "description": "Bad Request: message is too long"
        }),
    )])
    .await;
    let client = test_client(base_url);
    let buttons = vec![vec![InlineButton::new("Queue", "q:0123456789abcdef")]];

    let error = await_call(client.send_message_with_keyboard(123_456_789, "Choose", &buttons))
        .await
        .expect_err("keyboard send error should be preserved");
    assert_error_is_sanitized(&error, &[]);
    match error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } => {
            assert_eq!(error_code, 400);
            assert_eq!(description, "Bad Request: message is too long");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "sendMessage");
}

#[tokio::test]
async fn keyboard_validation_rejects_oversized_callback_data_without_network() {
    let (base_url, server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);

    let too_long = "q".repeat(65);
    let cases = [
        vec![vec![InlineButton::new("Too long", too_long.as_str())]],
        vec![vec![InlineButton::new("Empty data", "")]],
        vec![vec![InlineButton::new("   ", "q:0123456789abcdef")]],
        vec![Vec::new()],
    ];
    for buttons in cases {
        let error = await_call(client.send_message_with_keyboard(123, "text", &buttons))
            .await
            .expect_err("invalid keyboard must be rejected");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&error, &[too_long.as_str()]);
        assert!(!format!("{error:?}").contains(&"q".repeat(64)));
    }
    assert!(finish_mock(server).await.is_empty());
}

#[tokio::test]
async fn answer_callback_query_posts_id_and_optional_text() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(Value::Bool(true)),
        MockResponse::ok(Value::Bool(true)),
    ])
    .await;
    let client = test_client(base_url);

    await_call(client.answer_callback_query("cb-1", Some("Queued.")))
        .await
        .expect("answer with text");
    await_call(client.answer_callback_query("cb-2", None))
        .await
        .expect("answer without text");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_json_post(&requests[0], "answerCallbackQuery");
    assert_eq!(
        requests[0].body,
        json!({ "callback_query_id": "cb-1", "text": "Queued." })
    );
    assert_json_post(&requests[1], "answerCallbackQuery");
    assert_eq!(requests[1].body, json!({ "callback_query_id": "cb-2" }));
}

#[tokio::test]
async fn answer_callback_query_handles_false_result_api_error_and_empty_id() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(Value::Bool(false)),
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: query is too old"
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let false_result = await_call(client.answer_callback_query("cb-1", None))
        .await
        .expect_err("false result must be invalid");
    assert!(matches!(false_result, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&false_result, &[]);

    let api_error = await_call(client.answer_callback_query("cb-2", Some("text")))
        .await
        .expect_err("API error must be preserved");
    assert_error_is_sanitized(&api_error, &[]);
    match api_error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } => {
            assert_eq!(error_code, 400);
            assert_eq!(description, "Bad Request: query is too old");
        }
        other => panic!("unexpected error: {other:?}"),
    }
    assert_eq!(finish_mock(server).await.len(), 2);

    let (base_url, server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);
    let empty = await_call(client.answer_callback_query("   ", None))
        .await
        .expect_err("empty callback id must be rejected");
    assert!(matches!(empty, TelegramError::InvalidRequest(_)));
    assert_error_is_sanitized(&empty, &[]);
    assert!(finish_mock(server).await.is_empty());
}

#[tokio::test]
async fn get_updates_includes_offset_and_handles_empty_result() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(json!([]))]).await;
    let client = test_client(base_url);

    let updates = await_call(client.get_updates(Some(1_767_000_111), 5, &["message"]))
        .await
        .expect("getUpdates should succeed");
    assert!(updates.is_empty());

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "getUpdates");
    assert_eq!(
        requests[0].body,
        json!({
            "offset": 1_767_000_111_i64,
            "timeout": 5,
            "allowed_updates": ["message"]
        })
    );
}

#[tokio::test]
async fn get_updates_with_saturating_timeout_does_not_panic() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(json!([]))]).await;
    let client = test_client(base_url);

    let updates = await_call(client.get_updates(None, u64::MAX, &["message"]))
        .await
        .expect("saturating poll timeout should still complete");
    assert!(updates.is_empty());

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].body["timeout"], json!(u64::MAX));
}

#[tokio::test]
async fn send_message_posts_chat_id_and_text_and_accepts_extra_fields() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(json!({
        "message_id": 42,
        "from": { "id": 1, "is_bot": true, "first_name": "GhostLink" },
        "chat": { "id": 123_456_789, "type": "private" },
        "date": 1_767_000_000,
        "text": "pong"
    }))])
    .await;
    let client = test_client(base_url);

    await_call(client.send_message(123_456_789, "pong"))
        .await
        .expect("sendMessage should succeed");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "sendMessage");
    assert_eq!(
        requests[0].body,
        json!({ "chat_id": 123_456_789, "text": "pong" })
    );
}

#[tokio::test]
async fn api_errors_preserve_code_description_and_retry_after() {
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            429,
            json!({
                "ok": false,
                "error_code": 429,
                "description": "Too Many Requests: retry after 7",
                "parameters": { "retry_after": 7 }
            }),
        ),
        MockResponse::json(
            200,
            json!({
                "ok": false,
                "error_code": 409,
                "description": "Conflict: terminated by other getUpdates request"
            }),
        ),
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: chat not found"
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let rate_limit = await_call(client.delete_webhook())
        .await
        .expect_err("429 should be an error");
    assert_error_is_sanitized(&rate_limit, &[]);
    match rate_limit {
        TelegramError::Api {
            error_code,
            description,
            retry_after,
        } => {
            assert_eq!(error_code, 429);
            assert_eq!(description, "Too Many Requests: retry after 7");
            assert_eq!(retry_after, Some(7));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let conflict_error = await_call(client.get_updates(None, 0, &["message"]))
        .await
        .expect_err("ok:false with HTTP 200 should be an error");
    assert_error_is_sanitized(&conflict_error, &[]);
    match conflict_error {
        TelegramError::Api {
            error_code,
            description,
            retry_after,
        } => {
            assert_eq!(error_code, 409);
            assert_eq!(
                description,
                "Conflict: terminated by other getUpdates request"
            );
            assert_eq!(retry_after, None);
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let bad_request = await_call(client.send_message(123_456_789, "hello"))
        .await
        .expect_err("HTTP 400 should be an error");
    assert_error_is_sanitized(&bad_request, &[]);
    match bad_request {
        TelegramError::Api {
            error_code,
            description,
            retry_after,
        } => {
            assert_eq!(error_code, 400);
            assert_eq!(description, "Bad Request: chat not found");
            assert_eq!(retry_after, None);
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 3);
}

#[tokio::test]
async fn non_json_response_is_an_invalid_response_without_token_or_body() {
    let (base_url, server) = start_mock(vec![MockResponse::raw(
        200,
        "text/html",
        "<html>not json and not for errors</html>",
    )])
    .await;
    let base_url_text = base_url.as_str().to_owned();
    let client = test_client(base_url);

    let error = await_call(client.delete_webhook())
        .await
        .expect_err("non-JSON response should be an error");

    assert!(matches!(error, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&error, &[&base_url_text, "<html>", "not json"]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "deleteWebhook");
}

#[tokio::test]
async fn connection_drop_error_is_sanitized() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind closing listener");
    let addr = listener.local_addr().expect("closing listener address");
    let reader = tokio::spawn(async move {
        let accept = tokio::time::timeout(CALL_TIMEOUT, listener.accept())
            .await
            .expect("accept timed out");
        if let Ok((mut stream, _)) = accept {
            let mut buffer = [0u8; 2048];
            let _ = stream.read(&mut buffer).await;
            drop(stream);
        }
    });
    let base_url = Url::parse(&format!("http://{addr}/")).expect("parse loopback URL");
    let base_url_text = base_url.as_str().to_owned();
    let addr_text = addr.to_string();
    let client = test_client(base_url);

    let error = await_call(client.delete_webhook())
        .await
        .expect_err("connection drop should be a transport error");

    assert!(
        matches!(error, TelegramError::Request(_)),
        "unexpected error: {error:?}"
    );
    assert_error_is_sanitized(&error, &[&base_url_text, &addr_text, "/bottest-token/"]);
    reader.await.expect("reader task panicked");
}

#[tokio::test]
async fn malformed_message_update_does_not_echo_payload_or_token() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(json!([
        {
            "update_id": 500,
            "message": {
                "message_id": 1,
                "from": { "id": OWNER_ID, "is_bot": false, "first_name": "Owner" },
                "chat": { "type": "private" },
                "date": 1_767_000_000,
                "text": "sensitive payload text /start"
            }
        }
    ]))])
    .await;
    let base_url_text = base_url.as_str().to_owned();
    let client = test_client(base_url);

    let error = await_call(client.get_updates(None, 0, &["message"]))
        .await
        .expect_err("message without chat id should fail");

    assert!(matches!(error, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&error, &[&base_url_text, "sensitive payload text"]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "getUpdates");
}

#[test]
fn base_url_validation_allows_https_and_loopback_http_only() {
    for raw_url in [
        "https://api.telegram.org/",
        "http://127.0.0.1:8080/",
        "http://127.0.0.1:8080",
        "http://[::1]:8080/",
        "http://localhost:8080/",
    ] {
        let base_url = Url::parse(raw_url).expect("parse candidate base URL");
        let client = TelegramClient::with_base_url(test_token(), base_url)
            .unwrap_or_else(|error| panic!("{raw_url} should be accepted: {error}"));
        let debug = format!("{client:?}");
        assert!(debug.contains("[REDACTED]"));
        assert!(!debug.contains(TEST_TOKEN));
    }

    for raw_url in [
        "http://api.telegram.org/",
        "http://example.com/",
        "http://127.0.0.1.evil.example/",
        "http://0.0.0.0:8080/",
        "ftp://127.0.0.1/",
        "file:///tmp/telegram.sock",
        "https://user:fake-password@api.telegram.org/",
        "https://api.telegram.org/?query=1",
        "https://api.telegram.org/#fragment",
        "https://api.telegram.org/bot123:fake",
        "http://localhost:8080/bot123:fake",
    ] {
        let base_url = Url::parse(raw_url).expect("parse rejected base URL");
        let error = TelegramClient::with_base_url(test_token(), base_url)
            .expect_err("base URL should be rejected");
        assert!(
            matches!(error, TelegramError::InvalidBaseUrl),
            "unexpected error for {raw_url}: {error:?}"
        );
        assert_error_is_sanitized(
            &error,
            &[
                "fake-password",
                "api.telegram.org",
                "telegram.sock",
                "123:fake",
            ],
        );
    }
}

#[test]
fn telegram_client_debug_redacts_token() {
    let client = TelegramClient::new(test_token()).expect("default client");
    let debug = format!("{client:?}");
    assert!(debug.contains("TelegramClient"));
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains(TEST_TOKEN));
}

#[tokio::test]
async fn send_formatted_message_posts_parse_mode_and_handles_errors() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(json!({ "message_id": 61 })),
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: can't parse entities: Unsupported start tag"
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    await_call(client.send_formatted_message(123_456_789, "<b>Hi &amp; bye</b>", "HTML"))
        .await
        .expect("formatted sendMessage should succeed");

    let error = await_call(client.send_formatted_message(123_456_789, "<b>bad", "HTML"))
        .await
        .expect_err("API error must be preserved");
    assert_error_is_sanitized(&error, &[]);
    match error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } => {
            assert_eq!(error_code, 400);
            assert!(description.contains("parse entities"));
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_json_post(&requests[0], "sendMessage");
    assert_eq!(
        requests[0].body,
        json!({
            "chat_id": 123_456_789,
            "text": "<b>Hi &amp; bye</b>",
            "parse_mode": "HTML"
        })
    );
}

#[tokio::test]
async fn send_formatted_message_validation_rejects_invalid_parse_mode_without_network() {
    let (base_url, server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);
    let too_long = "H".repeat(33);

    for parse_mode in ["", "   ", "HTML\n", too_long.as_str()] {
        let error = await_call(client.send_formatted_message(123, "hello", parse_mode))
            .await
            .expect_err("invalid parse_mode must be rejected");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&error, &[too_long.as_str()]);
    }
    assert!(finish_mock(server).await.is_empty());
}

#[tokio::test]
async fn send_document_posts_multipart_fields_filename_bytes_caption_and_mime() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(json!({ "message_id": 71 })),
        MockResponse::ok(json!({ "message_id": 72 })),
        MockResponse::ok(json!({ "message_id": 73 })),
    ])
    .await;
    let client = test_client(base_url);
    let markdown = "# Title\n<hello> & bye\r\n".as_bytes();

    await_call(client.send_document(
        123_456_789,
        "ghostlink-response.md",
        markdown,
        Some("Response is too long for a message; attached as a file."),
        Some("HTML"),
    ))
    .await
    .expect("sendDocument markdown should succeed");
    await_call(client.send_document(123_456_789, "notes.txt", b"plain text", None, None))
        .await
        .expect("sendDocument txt should succeed");
    await_call(client.send_document(123_456_789, "archive.bin", b"\x00binary", None, None))
        .await
        .expect("sendDocument binary should succeed");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/bottest-token/sendDocument");
        let content_type = request.content_type.as_deref().unwrap_or_default();
        assert!(content_type.starts_with("multipart/form-data; boundary="));
    }

    let first = parse_multipart(&requests[0]);
    assert_eq!(part_text(&first, "chat_id"), "123456789");
    let document = part(&first, "document");
    assert_eq!(document.filename.as_deref(), Some("ghostlink-response.md"));
    assert_eq!(document.content_type.as_deref(), Some("text/markdown"));
    assert_eq!(document.data, markdown);
    assert_eq!(
        part_text(&first, "caption"),
        "Response is too long for a message; attached as a file."
    );
    assert_eq!(part_text(&first, "parse_mode"), "HTML");

    let second = parse_multipart(&requests[1]);
    let document = part(&second, "document");
    assert_eq!(document.filename.as_deref(), Some("notes.txt"));
    assert_eq!(document.content_type.as_deref(), Some("text/plain"));
    assert_eq!(document.data, b"plain text");
    assert!(second.iter().all(|part| part.name != "caption"));
    assert!(second.iter().all(|part| part.name != "parse_mode"));

    let third = parse_multipart(&requests[2]);
    let document = part(&third, "document");
    assert_eq!(document.filename.as_deref(), Some("archive.bin"));
    assert_eq!(
        document.content_type.as_deref(),
        Some("application/octet-stream")
    );
    assert_eq!(document.data, b"\x00binary");
}

#[tokio::test]
async fn send_document_validation_rejects_bad_inputs_without_network() {
    let (base_url, server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);
    let too_long_name = format!("{}.md", "a".repeat(253));
    let too_long_caption = "c".repeat(1025);

    type DocumentCall<'a> = (&'a str, &'a [u8], Option<&'a str>, Option<&'a str>);
    let invalid_calls: Vec<DocumentCall<'_>> = vec![
        ("", b"data", None, None),
        ("   ", b"data", None, None),
        ("dir/file.md", b"data", None, None),
        ("dir\\file.md", b"data", None, None),
        ("../secret.md", b"data", None, None),
        ("bad\nname.md", b"data", None, None),
        ("bad\u{0000}name.md", b"data", None, None),
        (" leading-space.md", b"data", None, None),
        ("trailing-space.md ", b"data", None, None),
        (too_long_name.as_str(), b"data", None, None),
        ("empty.md", b"", None, None),
        (
            "big-caption.md",
            b"data",
            Some(too_long_caption.as_str()),
            None,
        ),
        ("bad-mode.md", b"data", None, Some("")),
        ("bad-mode2.md", b"data", None, Some("   ")),
    ];
    for (filename, bytes, caption, parse_mode) in invalid_calls {
        let error = await_call(client.send_document(123, filename, bytes, caption, parse_mode))
            .await
            .expect_err("invalid document request must be rejected");
        assert!(
            matches!(error, TelegramError::InvalidRequest(_)),
            "unexpected error for {filename:?}: {error:?}"
        );
        assert_error_is_sanitized(&error, &[too_long_caption.as_str()]);
    }
    assert!(finish_mock(server).await.is_empty());
}

#[tokio::test]
async fn send_document_handles_api_errors_and_invalid_message_id_sanitized() {
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: file is too big"
            }),
        ),
        MockResponse::ok(json!({ "message_id": 0 })),
    ])
    .await;
    let client = test_client(base_url);

    let error = await_call(client.send_document(123, "response.md", b"bytes", None, None))
        .await
        .expect_err("API error must be preserved");
    assert_error_is_sanitized(&error, &[]);
    match error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } => {
            assert_eq!(error_code, 400);
            assert_eq!(description, "Bad Request: file is too big");
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let invalid = await_call(client.send_document(123, "response.md", b"bytes", None, None))
        .await
        .expect_err("non-positive message id must be invalid");
    assert!(matches!(invalid, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&invalid, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.target, "/bottest-token/sendDocument");
        assert!(
            request
                .content_type
                .as_deref()
                .unwrap_or_default()
                .starts_with("multipart/form-data")
        );
    }
}

#[tokio::test]
async fn send_formatted_message_with_keyboard_includes_parse_mode_and_returns_message_id() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(json!({ "message_id": 52 }))]).await;
    let client = test_client(base_url);
    let buttons = vec![
        vec![
            InlineButton::new("Once", "po:0123456789abcdef0123456789abcdef"),
            InlineButton::new("Always", "pa:0123456789abcdef0123456789abcdef"),
        ],
        vec![InlineButton::new(
            "Deny",
            "pd:0123456789abcdef0123456789abcdef",
        )],
    ];

    let message_id = await_call(client.send_formatted_message_with_keyboard(
        123_456_789,
        "<b>Permission request</b>",
        "HTML",
        &buttons,
    ))
    .await
    .expect("formatted keyboard send should succeed");
    assert_eq!(message_id, 52);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "sendMessage");
    assert_eq!(
        requests[0].body,
        json!({
            "chat_id": 123_456_789,
            "text": "<b>Permission request</b>",
            "parse_mode": "HTML",
            "reply_markup": {
                "inline_keyboard": [
                    [
                        { "text": "Once", "callback_data": "po:0123456789abcdef0123456789abcdef" },
                        { "text": "Always", "callback_data": "pa:0123456789abcdef0123456789abcdef" }
                    ],
                    [
                        { "text": "Deny", "callback_data": "pd:0123456789abcdef0123456789abcdef" }
                    ]
                ]
            }
        })
    );
}

#[tokio::test]
async fn send_formatted_message_with_keyboard_rejects_bad_parse_mode_without_network() {
    let (base_url, server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);
    let buttons = vec![vec![InlineButton::new("Once", "po:0123456789abcdef")]];

    for parse_mode in ["", "   ", "HTML\n", "H".repeat(33).as_str()] {
        let error = await_call(
            client.send_formatted_message_with_keyboard(123, "text", parse_mode, &buttons),
        )
        .await
        .expect_err("invalid parse mode must be rejected");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&error, &[]);
    }
    assert!(finish_mock(server).await.is_empty());
}

#[tokio::test]
async fn edit_message_reply_markup_posts_empty_inline_keyboard_and_accepts_true_or_message() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(Value::Bool(true)),
        MockResponse::ok(json!({ "message_id": 55, "chat": { "id": 123 } })),
    ])
    .await;
    let client = test_client(base_url);

    await_call(client.edit_message_reply_markup(123_456_789, 456))
        .await
        .expect("true result should be accepted");
    await_call(client.edit_message_reply_markup(123_456_789, 457))
        .await
        .expect("edited message object should be accepted");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for (index, message_id) in [456, 457].into_iter().enumerate() {
        assert_json_post(&requests[index], "editMessageReplyMarkup");
        assert_eq!(
            requests[index].body,
            json!({
                "chat_id": 123_456_789,
                "message_id": message_id,
                "reply_markup": { "inline_keyboard": [] }
            })
        );
    }
}

#[tokio::test]
async fn edit_message_reply_markup_validation_and_errors_are_sanitized() {
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: message to edit not found"
            }),
        ),
        MockResponse::ok(Value::Bool(false)),
        MockResponse::ok(json!({ "message_id": 0 })),
        MockResponse::ok(Value::Null),
    ])
    .await;
    let client = test_client(base_url);

    for (chat_id, message_id) in [(0, 10), (-5, 10), (10, 0), (10, -1)] {
        let error = await_call(client.edit_message_reply_markup(chat_id, message_id))
            .await
            .expect_err("invalid IDs must be rejected");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&error, &[]);
    }

    let api_error = await_call(client.edit_message_reply_markup(123, 456))
        .await
        .expect_err("API error must be preserved");
    assert_error_is_sanitized(&api_error, &[]);
    match api_error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } => {
            assert_eq!(error_code, 400);
            assert_eq!(description, "Bad Request: message to edit not found");
        }
        other => panic!("unexpected error: {other:?}"),
    }

    for _ in 0..3 {
        let error = await_call(client.edit_message_reply_markup(123, 456))
            .await
            .expect_err("unexpected result must be invalid");
        assert!(matches!(error, TelegramError::InvalidResponse(_)));
        assert_error_is_sanitized(&error, &[]);
    }

    let requests = finish_mock(server).await;
    // Four requests were expected by the mock: API error + three invalid results.
    assert_eq!(requests.len(), 4);
}

#[tokio::test]
async fn send_message_draft_posts_chat_draft_id_and_text_and_accepts_empty() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(Value::Bool(true)),
        MockResponse::ok(Value::Bool(true)),
    ])
    .await;
    let client = test_client(base_url);

    await_call(client.send_message_draft(123_456_789, 7, "Hello draft"))
        .await
        .expect("sendMessageDraft should accept true");
    await_call(client.send_message_draft(123_456_789, 7, ""))
        .await
        .expect("empty draft text is allowed by the Bot API");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_json_post(&requests[0], "sendMessageDraft");
    assert_eq!(
        requests[0].body,
        json!({
            "chat_id": 123_456_789,
            "draft_id": 7,
            "text": "Hello draft"
        })
    );
    assert_json_post(&requests[1], "sendMessageDraft");
    assert_eq!(
        requests[1].body,
        json!({
            "chat_id": 123_456_789,
            "draft_id": 7,
            "text": ""
        })
    );
}

#[tokio::test]
async fn send_message_draft_with_stop_options_serializes_flags_and_skips_false() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(Value::Bool(true)),
        MockResponse::ok(Value::Bool(true)),
        MockResponse::ok(Value::Bool(true)),
    ])
    .await;
    let client = test_client(base_url);

    await_call(client.send_message_draft_with_options(
        123_456_789,
        7,
        "Hello stoppable draft",
        DraftOptions::stoppable(),
    ))
    .await
    .expect("stoppable draft should succeed");
    await_call(client.send_message_draft_with_options(
        123_456_789,
        8,
        "only can stop",
        DraftOptions {
            can_stop: true,
            keep_on_stop: false,
        },
    ))
    .await
    .expect("can_stop-only draft should succeed");
    // Default options preserve the original JSON shape for compatibility.
    await_call(client.send_message_draft_with_options(
        123_456_789,
        9,
        "no options",
        DraftOptions::default(),
    ))
    .await
    .expect("default draft should succeed");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert_json_post(request, "sendMessageDraft");
    }
    assert_eq!(
        requests[0].body,
        json!({
            "chat_id": 123_456_789,
            "draft_id": 7,
            "text": "Hello stoppable draft",
            "can_stop": true,
            "keep_on_stop": true
        })
    );
    assert_eq!(
        requests[1].body,
        json!({
            "chat_id": 123_456_789,
            "draft_id": 8,
            "text": "only can stop",
            "can_stop": true
        })
    );
    assert_eq!(
        requests[2].body,
        json!({
            "chat_id": 123_456_789,
            "draft_id": 9,
            "text": "no options"
        })
    );
}

#[tokio::test]
async fn send_message_draft_with_options_validates_before_network() {
    let (base_url, server) = start_mock(vec![]).await;
    let client = test_client(base_url);
    let too_long = "😀".repeat(2049);
    for (chat_id, draft_id, text) in [
        (0, 1, "text"),
        (-5, 1, "text"),
        (123, 0, "text"),
        (123, -1, "text"),
        (123, 1, too_long.as_str()),
    ] {
        let error = await_call(client.send_message_draft_with_options(
            chat_id,
            draft_id,
            text,
            DraftOptions::stoppable(),
        ))
        .await
        .expect_err("invalid draft request must fail before network");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&error, &[text]);
    }
    let requests = finish_mock(server).await;
    assert!(requests.is_empty());
}

#[tokio::test]
async fn send_message_draft_validates_before_network_and_counts_utf16_units() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(Value::Bool(true))]).await;
    let client = test_client(base_url);

    let too_long = "😀".repeat(2049);
    for (chat_id, draft_id, text) in [
        (0, 1, "text"),
        (-5, 1, "text"),
        (123, 0, "text"),
        (123, -1, "text"),
        (123, 1, too_long.as_str()),
    ] {
        let error = await_call(client.send_message_draft(chat_id, draft_id, text))
            .await
            .expect_err("invalid draft request must fail before network");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&error, &[text]);
    }

    let exact_limit = "😀".repeat(2048);
    await_call(client.send_message_draft(123, 1, &exact_limit))
        .await
        .expect("exactly 4096 UTF-16 units is allowed");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "sendMessageDraft");
    assert_eq!(requests[0].body["text"], json!(exact_limit));
}

#[tokio::test]
async fn send_message_draft_rejects_false_and_sanitizes_errors_without_retry() {
    let secret_text = "draft secret content 12345";
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: draft text is invalid"
            }),
        ),
        MockResponse::ok(Value::Bool(false)),
        MockResponse::raw(200, "application/json", "not-json"),
    ])
    .await;
    let client = test_client(base_url);

    let api_error = await_call(client.send_message_draft(123, 1, secret_text))
        .await
        .expect_err("API error must be preserved");
    assert_error_is_sanitized(&api_error, &[secret_text]);
    match api_error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } => {
            assert_eq!(error_code, 400);
            assert_eq!(description, "Bad Request: draft text is invalid");
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let false_result = await_call(client.send_message_draft(123, 1, secret_text))
        .await
        .expect_err("false result must be rejected");
    assert!(matches!(false_result, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&false_result, &[secret_text]);

    let non_json = await_call(client.send_message_draft(123, 1, secret_text))
        .await
        .expect_err("non-JSON response must be rejected");
    assert!(matches!(non_json, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&non_json, &[secret_text]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert_json_post(request, "sendMessageDraft");
    }
}

#[tokio::test]
async fn retry_after_is_normalized_and_malformed_values_fall_back_safely() {
    let too_many = |parameters: Value| {
        MockResponse::json(
            429,
            json!({
                "ok": false,
                "error_code": 429,
                "description": "Too Many Requests: retry later",
                "parameters": parameters
            }),
        )
    };
    let (base_url, server) = start_mock(vec![
        too_many(json!({})),
        too_many(json!({ "retry_after": "7" })),
        too_many(json!({ "retry_after": -5 })),
        too_many(json!({ "retry_after": 0 })),
        too_many(json!({ "retry_after": 1.5 })),
        too_many(json!({ "retry_after": 999_999_999 })),
        too_many(json!({ "retry_after": 1 })),
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request: chat not found",
                "parameters": { "retry_after": 9 }
            }),
        ),
        MockResponse::json(
            429,
            json!({
                "ok": false,
                "error_code": 429,
                "description": "Too Many Requests: retry later",
                "parameters": ["not", "an", "object"]
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);
    let secret_text = "message content that must not leak";
    let expected = [
        None,
        None,
        None,
        None,
        None,
        Some(MAX_RETRY_AFTER_SECS),
        Some(1),
        None,
        None,
    ];
    for (index, expected_retry_after) in expected.into_iter().enumerate() {
        let error = await_call(client.send_message(123_456_789, secret_text))
            .await
            .expect_err("rate-limited or rejected send must fail");
        assert_eq!(
            error.retry_after(),
            expected_retry_after,
            "case {index}: {error:?}"
        );
        match &error {
            TelegramError::Api {
                error_code,
                retry_after,
                ..
            } => {
                assert_eq!(*error_code, if index == 7 { 400 } else { 429 });
                assert_eq!(*retry_after, expected_retry_after);
            }
            other => panic!("unexpected error: {other:?}"),
        }
        assert_error_is_sanitized(&error, &[secret_text]);
    }

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), expected.len());
    for request in &requests {
        assert_json_post(request, "sendMessage");
        assert_eq!(request.body["text"], json!(secret_text));
    }
}
