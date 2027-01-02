use std::future::Future;
use std::time::Duration;

use ghost_link_core::{
    CallbackQueryUpdate, ChatKind, CommandParse, ImageAttachment, ImageMime,
    MAX_IMAGE_ATTACHMENT_BYTES, MAX_IMAGE_REPORTED_FILE_SIZE, MAX_PDF_ATTACHMENT_BYTES,
    MAX_PDF_REPORTED_FILE_SIZE, MAX_VOICE_ATTACHMENT_BYTES, MAX_VOICE_DURATION_SECS,
    MAX_VOICE_REPORTED_FILE_SIZE, MessageAttachment, MessageUpdate, PDF_MIME, PdfAttachment,
    Redacted, StoppedGenerationUpdate, VOICE_MIME, VoiceAttachment, has_ogg_opus_magic,
    parse_command_input,
};
use ghost_link_tg::{
    BotCommand, DraftOptions, InlineButton, MAX_BOT_COMMAND_DESCRIPTION_CHARS,
    MAX_BOT_COMMAND_NAME_CHARS, MAX_BOT_COMMANDS, MAX_RETRY_AFTER_SECS, TelegramClient,
    TelegramError, Update, Url,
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
    body: Vec<u8>,
    omit_content_length: bool,
    content_length: Option<u64>,
}

impl MockResponse {
    fn ok(result: Value) -> Self {
        Self::json(200, json!({ "ok": true, "result": result }))
    }

    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            body: body.to_string().into_bytes(),
            omit_content_length: false,
            content_length: None,
        }
    }

    fn raw(status: u16, content_type: &'static str, body: &str) -> Self {
        Self {
            status,
            content_type,
            body: body.as_bytes().to_vec(),
            omit_content_length: false,
            content_length: None,
        }
    }

    fn raw_bytes(status: u16, content_type: &'static str, body: Vec<u8>) -> Self {
        Self {
            status,
            content_type,
            body,
            omit_content_length: false,
            content_length: None,
        }
    }

    fn without_content_length(mut self) -> Self {
        self.omit_content_length = true;
        self
    }

    fn with_content_length(mut self, length: u64) -> Self {
        self.content_length = Some(length);
        self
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

            let length_header = if response.omit_content_length {
                String::new()
            } else {
                format!(
                    "Content-Length: {}\r\n",
                    response
                        .content_length
                        .unwrap_or(response.body.len() as u64)
                )
            };
            let head = format!(
                "HTTP/1.1 {} {}\r\nContent-Type: {}\r\n{}Connection: close\r\n\r\n",
                response.status,
                reason_phrase(response.status),
                response.content_type,
                length_header
            );
            let _ = stream.write_all(head.as_bytes()).await;
            let _ = stream.write_all(&response.body).await;
            let _ = stream.flush().await;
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
            if secret.is_empty() {
                continue;
            }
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
            "start", "help", "mode", "projects", "project", "new", "sessions", "resume", "alias",
            "aliases", "unalias", "models", "model", "variant", "status", "cancel"
        ]
    );
    assert!(
        commands
            .iter()
            .all(|command| !command.description.is_empty())
    );
    assert!(commands.iter().all(|command| command.validate().is_ok()));
    assert!(commands.len() <= MAX_BOT_COMMANDS);

    // Every advertised command is recognized by the implemented parser.
    let parser_samples = [
        ("start", "/start"),
        ("help", "/help"),
        ("mode", "/mode bridge"),
        ("projects", "/projects"),
        ("project", "/project ghostlink"),
        ("new", "/new"),
        ("sessions", "/sessions"),
        ("resume", "/resume ses_test"),
        ("alias", "/alias work"),
        ("aliases", "/aliases"),
        ("unalias", "/unalias work"),
        ("models", "/models"),
        ("model", "/model provider/model"),
        ("variant", "/variant default"),
        ("status", "/status"),
        ("cancel", "/cancel"),
    ];
    assert_eq!(names, parser_samples.map(|(name, _)| name));
    for (name, sample) in parser_samples {
        assert!(
            matches!(parse_command_input(sample), CommandParse::Command(_)),
            "/{name} sample should parse as a command"
        );
    }
    let unsupported = "mirror";
    assert!(
        !names.contains(&unsupported),
        "{unsupported} is not implemented yet"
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
async fn set_my_commands_for_chat_serializes_scoped_body_for_multiple_and_empty_commands() {
    let commands = vec![
        BotCommand::new("start", "Start using GhostLink"),
        BotCommand::new("status", "Show GhostLink status"),
    ];
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(Value::Bool(true)),
        MockResponse::ok(Value::Bool(true)),
    ])
    .await;
    let client = test_client(base_url);

    let first = await_call(client.set_my_commands_for_chat(&commands, 123_456_789))
        .await
        .expect("scoped setMyCommands should succeed");
    let second = await_call(client.set_my_commands_for_chat(&[], 987_654_321))
        .await
        .expect("scoped setMyCommands with empty list should succeed");
    assert!(first);
    assert!(second);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_json_post(&requests[0], "setMyCommands");
    assert_eq!(
        requests[0].body,
        json!({
            "commands": commands,
            "scope": { "type": "chat", "chat_id": 123_456_789 }
        })
    );
    assert_json_post(&requests[1], "setMyCommands");
    assert_eq!(
        requests[1].body,
        json!({
            "commands": [],
            "scope": { "type": "chat", "chat_id": 987_654_321 }
        })
    );
}

#[tokio::test]
async fn delete_my_commands_for_chat_posts_only_chat_scope() {
    let (base_url, server) = start_mock(vec![MockResponse::ok(Value::Bool(true))]).await;
    let client = test_client(base_url);

    let result = await_call(client.delete_my_commands_for_chat(123_456_789))
        .await
        .expect("scoped deleteMyCommands should succeed");
    assert!(result);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_post(&requests[0], "deleteMyCommands");
    assert_eq!(
        requests[0].body,
        json!({ "scope": { "type": "chat", "chat_id": 123_456_789 } })
    );
}

#[tokio::test]
async fn bot_command_validation_enforces_telegram_limits() {
    assert!(BotCommand::new("a", "Description").validate().is_ok());
    let max_name = "a".repeat(MAX_BOT_COMMAND_NAME_CHARS);
    assert!(BotCommand::new(max_name, "Description").validate().is_ok());
    let max_description = "d".repeat(MAX_BOT_COMMAND_DESCRIPTION_CHARS);
    assert!(BotCommand::new("max", max_description).validate().is_ok());

    let too_long_name = "a".repeat(MAX_BOT_COMMAND_NAME_CHARS + 1);
    let too_long_description = "d".repeat(MAX_BOT_COMMAND_DESCRIPTION_CHARS + 1);
    let invalid = [
        ("", "Description"),
        (too_long_name.as_str(), "Description"),
        ("Upper", "Description"),
        ("with space", "Description"),
        ("slash/name", "Description"),
        ("dash-name", "Description"),
        ("valid", ""),
        ("valid", "   "),
        ("valid", too_long_description.as_str()),
        ("valid", "line\nbreak"),
    ];
    for (command, description) in invalid {
        let error = BotCommand::new(command, description)
            .validate()
            .expect_err("invalid command must be rejected");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
    }
}

#[tokio::test]
async fn scoped_menu_methods_validate_before_network() {
    let (base_url, server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);
    let valid = [BotCommand::new("start", "Start using GhostLink")];

    for chat_id in [0, -1, i64::MIN] {
        let set_error = await_call(client.set_my_commands_for_chat(&valid, chat_id))
            .await
            .expect_err("non-positive chat_id must be rejected");
        assert!(matches!(set_error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&set_error, &[]);

        let delete_error = await_call(client.delete_my_commands_for_chat(chat_id))
            .await
            .expect_err("non-positive chat_id must be rejected");
        assert!(matches!(delete_error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&delete_error, &[]);
    }

    let invalid_commands = [
        vec![BotCommand::new("", "Description")],
        vec![BotCommand::new("UPPER", "Description")],
        vec![BotCommand::new("bad-name", "Description")],
        vec![BotCommand::new("ok", "")],
        vec![BotCommand::new("ok", "line\nbreak")],
        vec![BotCommand::new("a", "d"); MAX_BOT_COMMANDS + 1],
    ];
    for commands in &invalid_commands {
        let error = await_call(client.set_my_commands_for_chat(commands, 123))
            .await
            .expect_err("invalid command list must be rejected");
        assert!(matches!(error, TelegramError::InvalidRequest(_)));
        assert_error_is_sanitized(&error, &[]);
    }
    let error = await_call(client.set_my_commands(&invalid_commands[0]))
        .await
        .expect_err("unscoped setMyCommands validates commands too");
    assert!(matches!(error, TelegramError::InvalidRequest(_)));

    assert!(
        finish_mock(server).await.is_empty(),
        "validation failures must not reach the network"
    );
}

#[tokio::test]
async fn scoped_menu_api_errors_are_token_redacted() {
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": "Bad Request test-token for secret scope"
            }),
        ),
        MockResponse::json(
            500,
            json!({
                "ok": false,
                "error_code": 500,
                "description": "Internal Server Error test-token"
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);
    let commands = BotCommand::default_commands();

    let set_error = await_call(client.set_my_commands_for_chat(&commands, 123_456_789))
        .await
        .expect_err("API error must be returned");
    assert!(matches!(
        set_error,
        TelegramError::Api {
            error_code: 400,
            ..
        }
    ));
    assert_error_is_sanitized(&set_error, &["Bad Request test-token"]);
    assert!(format!("{set_error}").contains("[REDACTED]"));

    let delete_error = await_call(client.delete_my_commands_for_chat(123_456_789))
        .await
        .expect_err("API error must be returned");
    assert!(matches!(
        delete_error,
        TelegramError::Api {
            error_code: 500,
            ..
        }
    ));
    assert_error_is_sanitized(&delete_error, &["Internal Server Error test-token"]);
    assert!(format!("{delete_error}").contains("[REDACTED]"));

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_json_post(&requests[0], "setMyCommands");
    assert_json_post(&requests[1], "deleteMyCommands");
}

#[tokio::test]
async fn scoped_menu_network_errors_are_sanitized() {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind closing listener");
    let addr = listener.local_addr().expect("closing listener address");
    let reader = tokio::spawn(async move {
        for _ in 0..2 {
            let accept = tokio::time::timeout(CALL_TIMEOUT, listener.accept())
                .await
                .expect("accept timed out");
            if let Ok((mut stream, _)) = accept {
                let mut buffer = [0u8; 4096];
                let _ = stream.read(&mut buffer).await;
                drop(stream);
            }
        }
    });
    let base_url = Url::parse(&format!("http://{addr}/")).expect("parse loopback URL");
    let base_url_text = base_url.as_str().to_owned();
    let addr_text = addr.to_string();
    let client = test_client(base_url);
    let commands = [BotCommand::new("start", "Start using GhostLink")];

    let set_error = await_call(client.set_my_commands_for_chat(&commands, 123_456_789))
        .await
        .expect_err("connection drop should fail");
    assert!(matches!(set_error, TelegramError::Request(_)));
    assert_error_is_sanitized(
        &set_error,
        &[&base_url_text, &addr_text, "/bottest-token/setMyCommands"],
    );

    let delete_error = await_call(client.delete_my_commands_for_chat(123_456_789))
        .await
        .expect_err("connection drop should fail");
    assert!(matches!(delete_error, TelegramError::Request(_)));
    assert_error_is_sanitized(
        &delete_error,
        &[
            &base_url_text,
            &addr_text,
            "/bottest-token/deleteMyCommands",
        ],
    );
    reader.await.expect("reader task panicked");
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
                message_id: Some(1),
                media_group_id: None,
                from_id: Some(OWNER_ID),
                chat_id: 123_456_789,
                chat_kind: ChatKind::Private,
                text: Some("/start".to_owned()),
                message_date: 1_767_000_000,
                attachment: None,
            }),
            Update::Message(MessageUpdate {
                update_id: 102,
                message_id: Some(2),
                media_group_id: None,
                from_id: Some(OWNER_ID),
                chat_id: -123_456,
                chat_kind: ChatKind::Group,
                text: Some("hello group".to_owned()),
                message_date: 1_767_000_001,
                attachment: None,
            }),
            Update::Message(MessageUpdate {
                update_id: 103,
                message_id: Some(3),
                media_group_id: None,
                from_id: Some(OWNER_ID),
                chat_id: -1_001_234_567_890,
                chat_kind: ChatKind::Supergroup,
                text: Some("hello supergroup".to_owned()),
                message_date: 1_767_000_002,
                attachment: None,
            }),
            Update::Message(MessageUpdate {
                update_id: 104,
                message_id: Some(4),
                media_group_id: None,
                from_id: None,
                chat_id: -1_009_999_999,
                chat_kind: ChatKind::Channel,
                text: Some("channel post".to_owned()),
                message_date: 1_767_000_003,
                attachment: None,
            }),
            Update::Message(MessageUpdate {
                update_id: 105,
                message_id: Some(5),
                media_group_id: None,
                from_id: None,
                chat_id: 123_456_789,
                chat_kind: ChatKind::Private,
                text: Some("/start".to_owned()),
                message_date: 1_767_000_004,
                attachment: None,
            }),
            Update::Message(MessageUpdate {
                update_id: 106,
                message_id: Some(6),
                media_group_id: None,
                from_id: Some(OWNER_ID),
                chat_id: 42,
                chat_kind: ChatKind::Unknown,
                text: Some("unknown chat kind".to_owned()),
                message_date: 1_767_000_005,
                attachment: None,
            }),
            Update::Message(MessageUpdate {
                update_id: 107,
                message_id: Some(7),
                media_group_id: None,
                from_id: Some(OWNER_ID),
                chat_id: 123_456_789,
                chat_kind: ChatKind::Private,
                text: None,
                message_date: 1_767_000_006,
                attachment: Some(MessageAttachment::Unsupported),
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
async fn send_photo_posts_multipart_fields_mime_bytes_caption_and_parse_mode() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(json!({ "message_id": 81 })),
        MockResponse::ok(json!({ "message_id": 82 })),
        MockResponse::ok(json!({ "message_id": 83 })),
    ])
    .await;
    let client = test_client(base_url);
    let jpeg = b"\xFF\xD8\xFFJPEG";
    let png = b"\x89PNG\r\n\x1a\nPNGDATA";
    let webp = b"RIFF\x00\x00\x00\x00WEBPDATA";

    await_call(client.send_photo(
        123_456_789,
        jpeg,
        ImageMime::Jpeg,
        Some("<i>caption &amp; text</i>"),
        Some("HTML"),
    ))
    .await
    .expect("sendPhoto jpeg should succeed");
    await_call(client.send_photo(123_456_789, png, ImageMime::Png, None, None))
        .await
        .expect("sendPhoto png should succeed");
    await_call(client.send_photo(
        123_456_789,
        webp,
        ImageMime::WebP,
        Some("plain caption"),
        None,
    ))
    .await
    .expect("sendPhoto webp should succeed");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 3);
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/bottest-token/sendPhoto");
        let content_type = request.content_type.as_deref().unwrap_or_default();
        assert!(content_type.starts_with("multipart/form-data; boundary="));
    }

    let first = parse_multipart(&requests[0]);
    assert_eq!(part_text(&first, "chat_id"), "123456789");
    let photo = part(&first, "photo");
    assert_eq!(photo.filename.as_deref(), Some("image.jpg"));
    assert_eq!(photo.content_type.as_deref(), Some("image/jpeg"));
    assert_eq!(photo.data, jpeg);
    assert_eq!(part_text(&first, "caption"), "<i>caption &amp; text</i>");
    assert_eq!(part_text(&first, "parse_mode"), "HTML");

    let second = parse_multipart(&requests[1]);
    let photo = part(&second, "photo");
    assert_eq!(photo.filename.as_deref(), Some("image.png"));
    assert_eq!(photo.content_type.as_deref(), Some("image/png"));
    assert_eq!(photo.data, png);
    assert!(second.iter().all(|part| part.name != "caption"));
    assert!(second.iter().all(|part| part.name != "parse_mode"));

    let third = parse_multipart(&requests[2]);
    let photo = part(&third, "photo");
    assert_eq!(photo.filename.as_deref(), Some("image.webp"));
    assert_eq!(photo.content_type.as_deref(), Some("image/webp"));
    assert_eq!(photo.data, webp);
    assert_eq!(part_text(&third, "caption"), "plain caption");
    assert!(third.iter().all(|part| part.name != "parse_mode"));
}

#[tokio::test]
async fn send_photo_validation_rejects_bad_inputs_without_network() {
    let (base_url, server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);
    let too_long_caption = "c".repeat(1025);
    let utf16_too_long_caption = "😀".repeat(513);
    let oversized = vec![0xFFu8; usize::try_from(MAX_IMAGE_ATTACHMENT_BYTES).unwrap() + 1];

    type PhotoCall<'a> = (i64, &'a [u8], ImageMime, Option<&'a str>, Option<&'a str>);
    let invalid_calls: Vec<PhotoCall<'_>> = vec![
        (0, b"\xFF\xD8\xFF", ImageMime::Jpeg, None, None),
        (-5, b"\xFF\xD8\xFF", ImageMime::Jpeg, None, None),
        (123, b"", ImageMime::Jpeg, None, None),
        (123, oversized.as_slice(), ImageMime::Jpeg, None, None),
        (
            123,
            b"\xFF\xD8\xFF",
            ImageMime::Jpeg,
            Some(too_long_caption.as_str()),
            None,
        ),
        (
            123,
            b"\xFF\xD8\xFF",
            ImageMime::Jpeg,
            Some(utf16_too_long_caption.as_str()),
            None,
        ),
        (123, b"\xFF\xD8\xFF", ImageMime::Jpeg, None, Some("")),
        (123, b"\xFF\xD8\xFF", ImageMime::Jpeg, None, Some("   ")),
        (
            123,
            b"\xFF\xD8\xFF",
            ImageMime::Jpeg,
            Some("captioned"),
            Some("HTML\n"),
        ),
    ];
    for (chat_id, bytes, mime, caption, parse_mode) in invalid_calls {
        let error = await_call(client.send_photo(chat_id, bytes, mime, caption, parse_mode))
            .await
            .expect_err("invalid photo request must be rejected");
        assert!(
            matches!(error, TelegramError::InvalidRequest(_)),
            "unexpected error: {error:?}"
        );
        if let Some(caption) = caption {
            assert_error_is_sanitized(&error, &[caption]);
        } else {
            assert_error_is_sanitized(&error, &[]);
        }
    }
    assert!(finish_mock(server).await.is_empty());
}

#[tokio::test]
async fn send_photo_api_transport_and_invalid_response_errors_are_sanitized() {
    let jpeg = b"\xFF\xD8\xFFJPEG";
    let caption = "secret photo caption";
    let encoded = "/9j/SlBFRw==";
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            400,
            json!({
                "ok": false,
                "error_code": 400,
                "description": format!(
                    "Bad Request test-token caption={caption} file=image.jpg data={encoded}"
                )
            }),
        ),
        MockResponse::ok(json!({ "message_id": 0 })),
    ])
    .await;
    let client = test_client(base_url);

    let error =
        await_call(client.send_photo(123, jpeg, ImageMime::Jpeg, Some(caption), Some("HTML")))
            .await
            .expect_err("API error must be preserved");
    assert_error_is_sanitized(&error, &[caption, "image.jpg", encoded]);
    match error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } => {
            assert_eq!(error_code, 400);
            assert!(description.contains("[REDACTED]"), "{description}");
        }
        other => panic!("unexpected error: {other:?}"),
    }

    let invalid = await_call(client.send_photo(123, jpeg, ImageMime::Jpeg, None, None))
        .await
        .expect_err("non-positive message id must be invalid");
    assert!(matches!(invalid, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&invalid, &[caption, "image.jpg", encoded]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.target, "/bottest-token/sendPhoto");
    }

    // Transport error with no mock response: request fails without leaking
    // token, photo bytes/base64, or caption.
    let (base_url, _server) = start_mock(Vec::new()).await;
    let client = test_client(base_url);
    let error =
        await_call(client.send_photo(123, jpeg, ImageMime::Jpeg, Some(caption), Some("HTML")))
            .await
            .expect_err("connection failure should be a transport error");
    assert!(matches!(error, TelegramError::Request(_)), "{error:?}");
    assert_error_is_sanitized(&error, &[caption, "image.jpg", encoded]);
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

const IMAGE_CAPTION: &str = "private caption text";

fn photo_message(update_id: i64, extra: Value) -> Value {
    let mut message = json!({
        "update_id": update_id,
        "message": {
            "message_id": 1,
            "date": 1_767_000_000_i64,
            "chat": { "id": 123_456_789_i64, "type": "private" },
            "from": { "id": 123_456_789_i64 },
        }
    });
    let object = message["message"].as_object_mut().expect("message object");
    if let Some(extra) = extra.as_object() {
        for (key, value) in extra {
            object.insert(key.clone(), value.clone());
        }
    }
    message
}

async fn parse_messages(wire: Vec<Value>) -> Vec<Update> {
    let (base_url, server) = start_mock(vec![MockResponse::ok(Value::Array(wire))]).await;
    let client = test_client(base_url);
    let updates = await_call(client.get_updates(None, 0, &["message"]))
        .await
        .expect("get_updates");
    assert_eq!(finish_mock(server).await.len(), 1);
    updates
}

fn image_attachment(update: &Update) -> (Option<&str>, &ImageAttachment) {
    let Update::Message(message) = update else {
        panic!("expected message update");
    };
    match message.attachment.as_ref().expect("attachment") {
        MessageAttachment::Image(attachment) => (message.text.as_deref(), attachment),
        other => panic!("expected image attachment, got {other:?}"),
    }
}

#[tokio::test]
async fn parses_photo_sizes_chooses_largest_deterministically_and_uses_caption() {
    let updates = parse_messages(vec![
        photo_message(
            1,
            json!({
                "caption": IMAGE_CAPTION,
                "photo": [
                    { "file_id": "small", "width": 90, "height": 90, "file_size": 100 },
                    { "file_id": "large", "width": 800, "height": 600, "file_size": 5000 },
                    { "file_id": "tie", "width": 600, "height": 800, "file_size": 5000 }
                ]
            }),
        ),
        photo_message(
            2,
            json!({
                "photo": [
                    { "file_id": "area-small", "width": 100, "height": 100 },
                    { "file_id": "area-large", "width": 300, "height": 200 }
                ]
            }),
        ),
        photo_message(
            3,
            json!({
                "photo": [
                    { "file_id": "with-size", "width": 400, "height": 400, "file_size": 900 },
                    { "file_id": "no-size", "width": 400, "height": 400 }
                ]
            }),
        ),
    ])
    .await;
    assert_eq!(updates.len(), 3);

    let (text, largest) = image_attachment(&updates[0]);
    assert_eq!(text, Some(IMAGE_CAPTION));
    assert_eq!(largest.file_id, "large");
    assert_eq!(largest.mime, ImageMime::Jpeg);
    assert_eq!(largest.file_size, Some(5000));
    assert_eq!(largest.file_name, None);

    let (text, area_largest) = image_attachment(&updates[1]);
    assert_eq!(text, None);
    assert_eq!(area_largest.file_id, "area-large");
    assert_eq!(area_largest.file_size, None);

    let (_, size_wins) = image_attachment(&updates[2]);
    assert_eq!(size_wins.file_id, "with-size");
}

#[tokio::test]
async fn parses_image_documents_with_caption_and_sanitized_filename() {
    let updates = parse_messages(vec![
        photo_message(
            1,
            json!({
                "caption": IMAGE_CAPTION,
                "document": {
                    "file_id": "doc-png",
                    "file_size": 2048,
                    "mime_type": "image/png",
                    "file_name": "../../etc/private-screenshot.png"
                }
            }),
        ),
        photo_message(
            2,
            json!({
                "document": {
                    "file_id": "doc-webp",
                    "mime_type": "IMAGE/WEBP"
                }
            }),
        ),
        photo_message(
            3,
            json!({
                "document": {
                    "file_id": "doc-jpeg",
                    "file_size": 11 * 1024 * 1024,
                    "mime_type": "image/jpeg",
                    "file_name": "photo.jpg"
                }
            }),
        ),
    ])
    .await;
    let (text, png) = image_attachment(&updates[0]);
    assert_eq!(text, Some(IMAGE_CAPTION));
    assert_eq!(png.mime, ImageMime::Png);
    assert_eq!(png.file_size, Some(2048));
    assert_eq!(png.file_name.as_deref(), Some("private-screenshot.png"));
    assert!(png.is_valid() && !png.is_oversized());
    let debug = format!("{:?}", updates[0]);
    assert!(!debug.contains("doc-png"), "{debug}");
    assert!(!debug.contains("private-screenshot.png"), "{debug}");
    assert!(!debug.contains(IMAGE_CAPTION), "{debug}");

    let (text, webp) = image_attachment(&updates[1]);
    assert_eq!(text, None);
    assert_eq!(webp.mime, ImageMime::WebP);
    assert_eq!(webp.file_size, None);

    let (_, oversized) = image_attachment(&updates[2]);
    assert!(oversized.is_oversized());
    assert_eq!(oversized.file_size, Some(11 * 1024 * 1024));
}

#[tokio::test]
async fn parses_pdf_documents_with_caption_sanitized_filename_and_bounds() {
    let oversized_size = MAX_PDF_ATTACHMENT_BYTES + 1;
    let updates = parse_messages(vec![
        photo_message(
            1,
            json!({
                "caption": "secret pdf caption",
                "document": {
                    "file_id": "pdf-doc-secret",
                    "file_size": 2048,
                    "mime_type": "application/pdf",
                    "file_name": "../../etc/private-report.pdf"
                }
            }),
        ),
        photo_message(
            2,
            json!({
                "document": {
                    "file_id": "pdf-uppercase",
                    "file_size": oversized_size,
                    "mime_type": " Application/PDF "
                }
            }),
        ),
        photo_message(
            3,
            json!({
                "document": {
                    "file_id": "pdf-bad-name",
                    "mime_type": "application/pdf",
                    "file_name": "bad\nname.pdf"
                }
            }),
        ),
    ])
    .await;
    let Update::Message(first) = &updates[0] else {
        panic!("expected message");
    };
    assert_eq!(first.text.as_deref(), Some("secret pdf caption"));
    let attachment = first
        .attachment
        .as_ref()
        .and_then(MessageAttachment::pdf)
        .expect("pdf attachment");
    assert_eq!(
        attachment,
        &PdfAttachment {
            file_id: "pdf-doc-secret".to_owned(),
            file_size: Some(2048),
            file_name: Some("private-report.pdf".to_owned()),
        }
    );
    assert_eq!(attachment.mime(), PDF_MIME);
    assert!(attachment.is_valid() && !attachment.is_oversized());
    let debug = format!("{:?}", updates[0]);
    for secret in ["pdf-doc-secret", "private-report.pdf", "secret pdf caption"] {
        assert!(!debug.contains(secret), "leaked {secret}: {debug}");
    }
    assert!(debug.contains("[REDACTED]"), "{debug}");

    let Update::Message(second) = &updates[1] else {
        panic!("expected message");
    };
    let oversized = second
        .attachment
        .as_ref()
        .and_then(MessageAttachment::pdf)
        .expect("oversized pdf metadata retained");
    assert_eq!(oversized.file_id, "pdf-uppercase");
    assert_eq!(oversized.file_size, Some(oversized_size));
    assert!(oversized.is_valid() && oversized.is_oversized());

    let Update::Message(third) = &updates[2] else {
        panic!("expected message");
    };
    let sanitized = third
        .attachment
        .as_ref()
        .and_then(MessageAttachment::pdf)
        .expect("pdf with rejected filename remains valid metadata");
    assert_eq!(sanitized.file_name, None);
    assert_eq!(sanitized.file_size, None);
    assert!(sanitized.is_valid());

    // The documented fallback is also used for the exact/trimmed MIME forms.
    assert_eq!(PDF_MIME, "application/pdf");
    assert_eq!(MAX_PDF_ATTACHMENT_BYTES, 10 * 1024 * 1024);
}

#[tokio::test]
async fn pdf_in_media_group_or_combined_media_is_unsupported_without_payload_leak() {
    let updates = parse_messages(vec![
        photo_message(
            1,
            json!({
                "media_group_id": "album-with-pdf",
                "message_id": 10,
                "caption": "secret album pdf caption",
                "document": {
                    "file_id": "secret-album-pdf-id",
                    "mime_type": "application/pdf",
                    "file_size": 1024,
                    "file_name": "secret.pdf"
                }
            }),
        ),
        photo_message(
            2,
            json!({
                "photo": [{ "file_id": "photo-id", "width": 10, "height": 10 }],
                "document": { "file_id": "pdf-combined-id", "mime_type": "application/pdf" }
            }),
        ),
        photo_message(
            3,
            json!({
                "sticker": { "file_id": "sticker-id" },
                "document": { "file_id": "pdf-with-sticker-id", "mime_type": "application/pdf" }
            }),
        ),
    ])
    .await;
    for (index, update) in updates.iter().enumerate() {
        let Update::Message(message) = update else {
            panic!("expected message");
        };
        assert_eq!(
            message.attachment,
            Some(MessageAttachment::Unsupported),
            "case {index}"
        );
    }
    let Update::Message(album_pdf) = &updates[0] else {
        panic!("expected message");
    };
    assert_eq!(album_pdf.media_group_id.as_deref(), Some("album-with-pdf"));
    let debug = format!("{:?}", updates[0]);
    for secret in [
        "secret-album-pdf-id",
        "secret.pdf",
        "secret album pdf caption",
    ] {
        assert!(!debug.contains(secret), "leaked {secret}: {debug}");
    }
}

#[tokio::test]
async fn unsupported_and_malformed_media_become_typed_markers() {
    let valid_photo = json!([{ "file_id": "ok", "width": 10, "height": 10 }]);
    let cases = vec![
        json!({ "document": { "file_id": "pdf-params", "mime_type": "application/pdf; charset=binary" } }),
        json!({ "document": { "file_id": "pdf-zero", "mime_type": "application/pdf", "file_size": 0 } }),
        json!({ "document": { "file_id": "pdf-huge", "mime_type": "application/pdf", "file_size": MAX_PDF_REPORTED_FILE_SIZE as i64 + 1 } }),
        json!({ "document": { "file_id": "pdf-bad\nid", "mime_type": "application/pdf" } }),
        json!({ "document": { "file_id": "octet", "mime_type": "application/octet-stream" } }),
        json!({ "document": { "file_id": "gif", "mime_type": "image/gif", "file_name": "a.gif" } }),
        json!({ "document": { "file_id": "missing-mime" } }),
        json!({ "document": { "file_id": "bad-size", "mime_type": "image/png", "file_size": 0 } }),
        json!({ "document": { "file_id": "neg-size", "mime_type": "image/png", "file_size": -5 } }),
        json!({ "document": { "file_id": "huge-size", "mime_type": "image/png", "file_size": MAX_IMAGE_REPORTED_FILE_SIZE as i64 + 1 } }),
        json!({ "document": { "file_id": "bad\nid", "mime_type": "image/png" } }),
        json!({ "photo": valid_photo.clone(), "document": { "file_id": "both", "mime_type": "image/png" } }),
        json!({ "photo": [] }),
        json!({ "photo": "not-an-array" }),
        json!({ "photo": [{ "file_id": "bad\nid", "width": 10, "height": 10 }] }),
        json!({ "photo": [{ "file_id": "zero-width", "width": 0, "height": 10 }] }),
        json!({ "photo": [{ "file_id": "neg-size", "width": 10, "height": 10, "file_size": -1 }] }),
        json!({ "photo": [{ "file_id": "bad", "width": 10, "height": 10 }], "sticker": { "file_id": "s" } }),
        json!({ "sticker": { "file_id": "sticker-id" } }),
        json!({ "video": { "file_id": "video-id" } }),
        json!({ "voice": { "file_id": "voice-id" } }),
        json!({ "audio": { "file_id": "audio-id" } }),
        json!({ "animation": { "file_id": "animation-id" } }),
    ];
    let wire = cases
        .into_iter()
        .enumerate()
        .map(|(index, extra)| photo_message(index as i64 + 1, extra))
        .collect();
    let updates = parse_messages(wire).await;
    for (index, update) in updates.iter().enumerate() {
        let Update::Message(message) = update else {
            panic!("expected message");
        };
        assert_eq!(
            message.attachment,
            Some(MessageAttachment::Unsupported),
            "case {index} must be unsupported"
        );
        assert!(
            !format!("{update:?}").contains("file_id"),
            "raw file_id key must not be rendered"
        );
    }
}

#[tokio::test]
async fn get_file_posts_file_id_and_parses_path_and_optional_size() {
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(json!({ "file_path": "photos/file_7.jpg", "file_size": 321 })),
        MockResponse::ok(json!({ "file_path": "documents/image.png" })),
    ])
    .await;
    let client = test_client(base_url);

    let first = await_call(client.get_file("file-id-1"))
        .await
        .expect("get_file");
    assert_eq!(first.file_path(), "photos/file_7.jpg");
    assert_eq!(first.file_size(), Some(321));
    let debug = format!("{first:?}");
    assert!(!debug.contains("photos/file_7.jpg"), "{debug}");
    assert!(!debug.contains(TEST_TOKEN), "{debug}");

    let second = await_call(client.get_file("file-id-2"))
        .await
        .expect("get_file");
    assert_eq!(second.file_path(), "documents/image.png");
    assert_eq!(second.file_size(), None);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for (request, file_id) in requests.iter().zip(["file-id-1", "file-id-2"]) {
        assert_json_post(request, "getFile");
        assert_eq!(request.body, json!({ "file_id": file_id }));
    }
}

#[tokio::test]
async fn get_file_rejects_invalid_id_without_network_and_scrubs_errors() {
    let (base_url, server) = start_mock(vec![]).await;
    let client = test_client(base_url);
    for bad_id in ["", "has space", "line\nbreak", &"a".repeat(513)] {
        let error = await_call(client.get_file(bad_id))
            .await
            .expect_err("invalid file_id must be rejected");
        assert_error_is_sanitized(&error, &[]);
    }
    assert!(finish_mock(server).await.is_empty());

    let (base_url, server) = start_mock(vec![MockResponse::json(
        400,
        json!({
            "ok": false,
            "error_code": 400,
            "description": "bad file test-token file-id-secret"
        }),
    )])
    .await;
    let client = test_client(base_url);
    let error = await_call(client.get_file("file-id-secret"))
        .await
        .expect_err("api error");
    assert_error_is_sanitized(&error, &["file-id-secret"]);
    assert!(!format!("{error}").contains("test-token"));
    assert!(finish_mock(server).await.len() == 1);
}

#[tokio::test]
async fn get_file_rejects_unsafe_paths_and_invalid_sizes() {
    let bad_results = vec![
        json!({ "file_path": "/etc/passwd" }),
        json!({ "file_path": "../secret" }),
        json!({ "file_path": "photos/../secret" }),
        json!({ "file_path": "photos//file.jpg" }),
        json!({ "file_path": "photos/file name.jpg" }),
        json!({ "file_path": "photos/file.jpg?x=1" }),
        json!({ "file_path": "photos\\file.jpg" }),
        json!({ "file_path": "photos/%2e%2e" }),
        json!({ "file_path": "" }),
        json!({ "file_path": "photos/file.jpg", "file_size": 0 }),
        json!({ "file_path": "photos/file.jpg", "file_size": -4 }),
        json!({ "file_path": "photos/file.jpg", "file_size": "big" }),
        json!({}),
    ];
    for result in bad_results {
        let (base_url, server) = start_mock(vec![MockResponse::ok(result.clone())]).await;
        let client = test_client(base_url);
        let error = await_call(client.get_file("file-id"))
            .await
            .expect_err("unsafe getFile result must be rejected");
        assert_error_is_sanitized(&error, &["file-id", "passwd", "secret"]);
        assert!(finish_mock(server).await.len() == 1);
    }
}

#[tokio::test]
async fn pdf_get_file_and_download_use_bounded_endpoint_and_scrub_secrets() {
    let pdf = b"%PDF-1.7\n1 0 obj\n<<>>\nendobj\n%%EOF\n".to_vec();
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(json!({
            "file_path": "documents/private.pdf",
            "file_size": pdf.len()
        })),
        MockResponse::raw_bytes(200, "application/pdf", pdf.clone()),
    ])
    .await;
    let client = test_client(base_url);
    let file = await_call(client.get_file("secret-pdf-file-id"))
        .await
        .expect("getFile pdf");
    assert_eq!(file.file_path(), "documents/private.pdf");
    assert_eq!(file.file_size(), Some(pdf.len() as u64));
    let debug = format!("{file:?}");
    assert!(!debug.contains("documents/private.pdf"), "{debug}");
    assert!(!debug.contains(TEST_TOKEN), "{debug}");
    let downloaded = await_call(client.download_file_bytes(file.file_path()))
        .await
        .expect("download pdf");
    assert_eq!(downloaded, pdf);
    assert!(downloaded.starts_with(b"%PDF-"));
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].body, json!({ "file_id": "secret-pdf-file-id" }));
    assert_eq!(
        requests[1].target,
        "/file/bottest-token/documents/private.pdf"
    );

    // getFile errors scrub both the token and file_id.
    let (base_url, server) = start_mock(vec![MockResponse::raw(
        400,
        "application/json",
        r#"{"ok":false,"error_code":400,"description":"bad test-token for secret-pdf-file-id"}"#,
    )])
    .await;
    let client = test_client(base_url);
    let error = await_call(client.get_file("secret-pdf-file-id"))
        .await
        .expect_err("getFile error");
    assert_error_is_sanitized(&error, &["secret-pdf-file-id", "bad test-token"]);
    assert!(finish_mock(server).await.len() == 1);

    // PDF downloads use the same 10 MiB cap and token scrubbing.
    let oversized = vec![b'%'; usize::try_from(MAX_PDF_ATTACHMENT_BYTES).unwrap() + 1];
    let (base_url, server) = start_mock(vec![MockResponse::raw_bytes(
        200,
        "application/pdf",
        oversized,
    )])
    .await;
    let client = test_client(base_url);
    let error = await_call(
        client.download_file_bytes_capped("documents/too_big.pdf", MAX_PDF_ATTACHMENT_BYTES),
    )
    .await
    .expect_err("oversized pdf");
    assert!(matches!(error, TelegramError::FileTooLarge), "{error:?}");
    assert_error_is_sanitized(&error, &["documents/too_big.pdf"]);
    assert!(finish_mock(server).await.len() == 1);
}

#[tokio::test]
async fn download_file_bytes_uses_file_endpoint_and_caps_payload() {
    let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
    let (base_url, server) = start_mock(vec![MockResponse::raw_bytes(
        200,
        "application/octet-stream",
        png.clone(),
    )])
    .await;
    let client = test_client(base_url);
    let bytes = await_call(client.download_file_bytes("photos/file_7.jpg"))
        .await
        .expect("download");
    assert_eq!(bytes, png);
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, "/file/bottest-token/photos/file_7.jpg");

    // Zero-byte bodies are rejected.
    let (base_url, server) = start_mock(vec![MockResponse::raw_bytes(
        200,
        "application/octet-stream",
        Vec::new(),
    )])
    .await;
    let client = test_client(base_url);
    let error = await_call(client.download_file_bytes("photos/empty.jpg"))
        .await
        .expect_err("empty download");
    assert_error_is_sanitized(&error, &["photos/empty.jpg"]);
    assert!(finish_mock(server).await.len() == 1);

    // Oversized Content-Length and streamed oversize payloads are rejected.
    let oversized = vec![0xAAu8; usize::try_from(MAX_IMAGE_ATTACHMENT_BYTES).unwrap() + 1];
    let (base_url, server) = start_mock(vec![
        MockResponse::raw_bytes(200, "application/octet-stream", oversized.clone()),
        MockResponse::raw_bytes(200, "application/octet-stream", oversized)
            .without_content_length(),
    ])
    .await;
    let client = test_client(base_url);
    for path in ["photos/big-header.jpg", "photos/big-stream.jpg"] {
        let error = await_call(client.download_file_bytes(path))
            .await
            .expect_err("oversized download");
        assert!(matches!(error, TelegramError::FileTooLarge), "{error:?}");
        assert_error_is_sanitized(&error, &[path]);
    }
    assert!(finish_mock(server).await.len() == 2);
}

#[tokio::test]
async fn download_file_bytes_rejects_unsafe_paths_and_sanitizes_http_errors() {
    let (base_url, server) = start_mock(vec![]).await;
    let client = test_client(base_url);
    for bad_path in [
        "",
        "/etc/passwd",
        "../secret",
        "photos/../secret",
        "photos//file.jpg",
        "photos/./file.jpg",
        "photos/file name.jpg",
        "photos/file.jpg?token=1",
        "photos\\file.jpg",
        "photos/%2e%2e",
        "photos/file\n.jpg",
        &"a".repeat(513),
    ] {
        let error = await_call(client.download_file_bytes(bad_path))
            .await
            .expect_err("unsafe file_path must be rejected");
        assert_error_is_sanitized(&error, &[bad_path]);
    }
    assert!(finish_mock(server).await.is_empty());

    let (base_url, server) = start_mock(vec![MockResponse::raw(
        404,
        "application/json",
        r#"{"ok":false,"error_code":404,"description":"bad test-token path"}"#,
    )])
    .await;
    let client = test_client(base_url);
    let error = await_call(client.download_file_bytes("photos/missing.jpg"))
        .await
        .expect_err("http error");
    let display = format!("{error}");
    assert!(display.contains("404"), "{display}");
    assert_error_is_sanitized(&error, &["photos/missing.jpg", "path"]);
    assert!(finish_mock(server).await.len() == 1);
}

#[tokio::test]
async fn parses_media_group_id_and_message_id_for_album_items() {
    let updates = parse_messages(vec![
        photo_message(
            1,
            json!({
                "message_id": 77,
                "media_group_id": "AgAA_album-group_1",
                "caption": "album item caption",
                "photo": [{ "file_id": "album-photo-1", "width": 800, "height": 600, "file_size": 123 }]
            }),
        ),
        photo_message(
            2,
            json!({
                "document": {
                    "file_id": "album-doc-2",
                    "mime_type": "image/png",
                    "file_name": "second.png"
                },
                "media_group_id": "AgAA_album-group_1",
                "message_id": 78
            }),
        ),
    ])
    .await;
    let Update::Message(first) = &updates[0] else {
        panic!("expected message");
    };
    assert_eq!(first.message_id, Some(77));
    assert_eq!(first.media_group_id.as_deref(), Some("AgAA_album-group_1"));
    assert_eq!(first.text.as_deref(), Some("album item caption"));
    match first.attachment.as_ref().expect("attachment") {
        MessageAttachment::Image(attachment) => {
            assert_eq!(attachment.file_id, "album-photo-1");
            assert_eq!(attachment.mime, ImageMime::Jpeg);
        }
        other => panic!("expected image, got {other:?}"),
    }
    let debug = format!("{first:?}");
    assert!(!debug.contains("album-photo-1"), "{debug}");
    assert!(!debug.contains("album item caption"), "{debug}");

    let Update::Message(second) = &updates[1] else {
        panic!("expected message");
    };
    assert_eq!(second.message_id, Some(78));
    assert_eq!(second.media_group_id.as_deref(), Some("AgAA_album-group_1"));
    match second.attachment.as_ref().expect("attachment") {
        MessageAttachment::Image(attachment) => {
            assert_eq!(attachment.file_id, "album-doc-2");
            assert_eq!(attachment.mime, ImageMime::Png);
            assert_eq!(attachment.file_name.as_deref(), Some("second.png"));
        }
        other => panic!("expected image, got {other:?}"),
    }
}

#[tokio::test]
async fn malformed_media_group_ids_and_invalid_message_ids_are_safe() {
    let long_group = "a".repeat(129);
    let mut wire = Vec::new();
    for (index, bad_group) in [
        json!(""),
        json!("bad group"),
        json!("slash/group"),
        json!("dot.group"),
        json!(long_group),
        json!(12345),
        json!(true),
    ]
    .into_iter()
    .enumerate()
    {
        wire.push(photo_message(
            index as i64 + 1,
            json!({
                "media_group_id": bad_group,
                "message_id": 10 + index as i64,
                "photo": [{ "file_id": "valid-file", "width": 10, "height": 10 }]
            }),
        ));
    }
    // Missing, non-positive, and non-integer message_id values are ignored;
    // album ordering falls back to update_id in the poller.
    for (index, bad_message_id) in [json!(0), json!(-3), json!("7"), json!(1.5), Value::Null]
        .into_iter()
        .enumerate()
    {
        wire.push(photo_message(
            100 + index as i64,
            json!({
                "media_group_id": "valid-group",
                "message_id": bad_message_id,
                "photo": [{ "file_id": "valid-file", "width": 10, "height": 10 }]
            }),
        ));
    }
    let updates = parse_messages(wire).await;
    for update in updates.iter().take(7) {
        let Update::Message(message) = update else {
            panic!("expected message");
        };
        assert_eq!(message.media_group_id, None);
        assert_eq!(message.attachment, Some(MessageAttachment::Unsupported));
        assert!(!format!("{update:?}").contains("valid-file"));
    }
    for update in updates.iter().skip(7) {
        let Update::Message(message) = update else {
            panic!("expected message");
        };
        assert_eq!(message.media_group_id.as_deref(), Some("valid-group"));
        assert_eq!(message.message_id, None);
        assert!(matches!(
            message.attachment,
            Some(MessageAttachment::Image(_))
        ));
    }
}

#[tokio::test]
async fn album_items_with_unsupported_or_malformed_media_keep_group_and_marker() {
    let cases = vec![
        json!({ "document": { "file_id": "pdf", "mime_type": "application/pdf" } }),
        json!({ "voice": { "file_id": "voice-id" } }),
        json!({ "audio": { "file_id": "audio-id" } }),
        json!({ "sticker": { "file_id": "sticker-id" } }),
        json!({ "document": { "file_id": "gif", "mime_type": "image/gif" } }),
        json!({
            "photo": [{ "file_id": "ok", "width": 10, "height": 10 }],
            "document": { "file_id": "both", "mime_type": "image/png" }
        }),
        json!({ "photo": [] }),
        json!({ "photo": [{ "file_id": "bad id", "width": 10, "height": 10 }] }),
    ];
    for (index, extra) in cases.into_iter().enumerate() {
        let mut extra = extra.as_object().expect("object").clone();
        extra.insert("media_group_id".to_owned(), json!("album_unsupported"));
        extra.insert("message_id".to_owned(), json!(index as i64 + 1));
        let updates =
            parse_messages(vec![photo_message(index as i64 + 1, Value::Object(extra))]).await;
        let Update::Message(message) = &updates[0] else {
            panic!("expected message");
        };
        assert_eq!(message.media_group_id.as_deref(), Some("album_unsupported"));
        assert_eq!(
            message.attachment,
            Some(MessageAttachment::Unsupported),
            "case {index}"
        );
        assert!(!format!("{message:?}").contains("file_id"), "case {index}");
    }
}

#[tokio::test]
async fn download_file_bytes_capped_enforces_custom_cap_and_zero_cap_rejected() {
    let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
    let (base_url, server) = start_mock(vec![
        MockResponse::raw_bytes(200, "application/octet-stream", png.clone()),
        MockResponse::raw_bytes(200, "application/octet-stream", png.clone()),
    ])
    .await;
    let client = test_client(base_url);
    let bytes = await_call(client.download_file_bytes_capped("photos/small.png", 32))
        .await
        .expect("under cap succeeds");
    assert_eq!(bytes, png);
    let error = await_call(client.download_file_bytes_capped("photos/small.png", 4)).await;
    assert!(matches!(error, Err(TelegramError::FileTooLarge)));
    let error = await_call(client.download_file_bytes_capped("photos/small.png", 0))
        .await
        .expect_err("zero cap rejected before network");
    assert!(matches!(error, TelegramError::InvalidRequest(_)));
    assert_error_is_sanitized(&error, &["photos/small.png"]);
    assert_eq!(finish_mock(server).await.len(), 2);
}

fn ogg_opus_bytes() -> Vec<u8> {
    let mut bytes = b"OggS".to_vec();
    bytes.extend_from_slice(&[0u8; 24]);
    bytes.extend_from_slice(b"OpusHead");
    bytes.extend_from_slice(&[1u8; 16]);
    bytes
}

#[tokio::test]
async fn parses_voice_messages_with_bounds_mime_variants_and_redaction() {
    let oversized_size = MAX_VOICE_ATTACHMENT_BYTES + 1;
    let updates = parse_messages(vec![
        photo_message(
            1,
            json!({
                "caption": "secret voice caption /new",
                "voice": {
                    "file_id": "voice-secret-file-id",
                    "duration": 12,
                    "file_size": 2048,
                    "mime_type": " Audio/OGG "
                }
            }),
        ),
        photo_message(
            2,
            json!({
                "voice": {
                    "file_id": "voice-no-mime",
                    "duration": MAX_VOICE_DURATION_SECS,
                    "file_name": "ignored-name.ogg"
                }
            }),
        ),
        photo_message(
            3,
            json!({
                "voice": {
                    "file_id": "voice-oversized",
                    "duration": 1,
                    "mime_type": null,
                    "file_size": oversized_size
                }
            }),
        ),
    ])
    .await;
    let Update::Message(first) = &updates[0] else {
        panic!("expected message");
    };
    assert_eq!(first.text.as_deref(), Some("secret voice caption /new"));
    let attachment = first
        .attachment
        .as_ref()
        .and_then(MessageAttachment::voice)
        .expect("voice attachment");
    assert_eq!(
        attachment,
        &VoiceAttachment {
            file_id: "voice-secret-file-id".to_owned(),
            file_size: Some(2048),
            duration_secs: 12,
        }
    );
    assert_eq!(attachment.mime(), VOICE_MIME);
    assert!(attachment.is_valid() && !attachment.is_oversized());
    let debug = format!("{:?}", updates[0]);
    for secret in [
        "voice-secret-file-id",
        "secret voice caption /new",
        "ignored-name.ogg",
    ] {
        assert!(!debug.contains(secret), "leaked {secret}: {debug}");
    }
    assert!(debug.contains("[REDACTED]"), "{debug}");

    let Update::Message(second) = &updates[1] else {
        panic!("expected message");
    };
    let no_mime = second
        .attachment
        .as_ref()
        .and_then(MessageAttachment::voice)
        .expect("absent mime accepted");
    assert_eq!(no_mime.duration_secs, 300);
    assert_eq!(no_mime.file_size, None);

    let Update::Message(third) = &updates[2] else {
        panic!("expected message");
    };
    let oversized = third
        .attachment
        .as_ref()
        .and_then(MessageAttachment::voice)
        .expect("oversized metadata retained");
    assert_eq!(oversized.file_size, Some(oversized_size));
    assert!(oversized.is_valid() && oversized.is_oversized());
    assert!(!format!("{:?}", updates[2]).contains("voice-oversized"));
    assert_eq!(VOICE_MIME, "audio/ogg");
}

#[tokio::test]
async fn invalid_voice_metadata_audio_music_combinations_and_albums_are_unsupported() {
    let valid_voice = json!({
        "file_id": "agree-voice",
        "duration": 10,
        "mime_type": "audio/ogg"
    });
    let cases = vec![
        json!({ "voice": valid_voice.clone(), "audio": { "file_id": "music-id", "duration": 10 } }),
        json!({ "voice": valid_voice.clone(), "photo": [{ "file_id": "p", "width": 10, "height": 10 }] }),
        json!({ "voice": valid_voice.clone(), "document": { "file_id": "d", "mime_type": "audio/ogg" } }),
        json!({ "voice": valid_voice.clone(), "sticker": { "file_id": "s" } }),
        json!({ "voice": valid_voice.clone(), "video": { "file_id": "v" } }),
        json!({ "audio": { "file_id": "music-only", "duration": 10, "mime_type": "audio/mpeg" } }),
        json!({ "voice": "not-an-object" }),
        json!({ "voice": [] }),
        json!({ "voice": { "file_id": "bad id", "duration": 10 } }),
        json!({ "voice": { "file_id": "no-duration" } }),
        json!({ "voice": { "file_id": "zero", "duration": 0 } }),
        json!({ "voice": { "file_id": "negative", "duration": -1 } }),
        json!({ "voice": { "file_id": "too-long", "duration": 301 } }),
        json!({ "voice": { "file_id": "string", "duration": "10" } }),
        json!({ "voice": { "file_id": "float", "duration": 10.5 } }),
        json!({ "voice": { "file_id": "bool", "duration": true } }),
        json!({ "voice": { "file_id": "mime-empty", "duration": 10, "mime_type": "" } }),
        json!({ "voice": { "file_id": "mime-mpeg", "duration": 10, "mime_type": "audio/mpeg" } }),
        json!({ "voice": { "file_id": "mime-params", "duration": 10, "mime_type": "audio/ogg; codecs=opus" } }),
        json!({ "voice": { "file_id": "mime-number", "duration": 10, "mime_type": 5 } }),
        json!({ "voice": { "file_id": "size-zero", "duration": 10, "file_size": 0 } }),
        json!({ "voice": { "file_id": "size-neg", "duration": 10, "file_size": -5 } }),
        json!({ "voice": { "file_id": "size-bool", "duration": 10, "file_size": true } }),
        json!({ "voice": { "file_id": "size-huge", "duration": 10, "file_size": MAX_VOICE_REPORTED_FILE_SIZE as i64 + 1 } }),
        json!({ "media_group_id": "voice-album", "message_id": 10, "voice": valid_voice.clone() }),
    ];
    let wire = cases
        .into_iter()
        .enumerate()
        .map(|(index, extra)| photo_message(index as i64 + 1, extra))
        .collect();
    let updates = parse_messages(wire).await;
    for (index, update) in updates.iter().enumerate() {
        let Update::Message(message) = update else {
            panic!("expected message");
        };
        assert_eq!(
            message.attachment,
            Some(MessageAttachment::Unsupported),
            "case {index} must be unsupported"
        );
        let debug = format!("{update:?}");
        assert!(!debug.contains("agree-voice"), "leaked: {debug}");
        assert!(!debug.contains("music-id"), "leaked: {debug}");
    }
}

#[test]
fn voice_magic_helper_validates_ogg_opus_boundaries() {
    let valid = ogg_opus_bytes();
    assert!(has_ogg_opus_magic(&valid));
    assert!(VoiceAttachment::matches_magic(&valid));
    assert!(!has_ogg_opus_magic(b""));
    assert!(!has_ogg_opus_magic(b"OggS"));
    assert!(!has_ogg_opus_magic(b"OggS012345678901234567890123"));
    assert!(!has_ogg_opus_magic(
        b"NotOggS012345678901234567890123OpusHead"
    ));
    assert!(!has_ogg_opus_magic(b"OggSOpusHea"));
    assert!(has_ogg_opus_magic(b"OggSOpusHead"));
    let mut at_57 = b"OggS".to_vec();
    at_57.resize(57, b'x');
    at_57.extend_from_slice(b"OpusHead");
    assert!(
        !has_ogg_opus_magic(&at_57),
        "OpusHead beyond first 64 bytes"
    );
    let mut at_56 = b"OggS".to_vec();
    at_56.resize(56, b'x');
    at_56.extend_from_slice(b"OpusHead");
    assert!(has_ogg_opus_magic(&at_56));
}

#[tokio::test]
async fn voice_download_uses_bounded_cap_rejects_empty_and_scrubs_secrets() {
    let voice = ogg_opus_bytes();
    let (base_url, server) = start_mock(vec![
        MockResponse::ok(json!({
            "file_path": "voice/private_voice.ogg",
            "file_size": voice.len()
        })),
        MockResponse::raw_bytes(200, "audio/ogg", voice.clone()),
    ])
    .await;
    let client = test_client(base_url);
    let file = await_call(client.get_file("voice-download-secret-id"))
        .await
        .expect("getFile voice");
    let bytes =
        await_call(client.download_file_bytes_capped(file.file_path(), MAX_VOICE_ATTACHMENT_BYTES))
            .await
            .expect("download voice");
    assert_eq!(bytes, voice);
    assert!(VoiceAttachment::matches_magic(&bytes));
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].body,
        json!({ "file_id": "voice-download-secret-id" })
    );
    assert_eq!(
        requests[1].target,
        "/file/bottest-token/voice/private_voice.ogg"
    );

    // Oversized Content-Length is rejected before streaming the body.
    let (base_url, server) = start_mock(vec![
        MockResponse::raw_bytes(200, "audio/ogg", Vec::new())
            .with_content_length(MAX_VOICE_ATTACHMENT_BYTES + 1),
    ])
    .await;
    let client = test_client(base_url);
    let error = await_call(
        client.download_file_bytes_capped("voice/oversized.ogg", MAX_VOICE_ATTACHMENT_BYTES),
    )
    .await
    .expect_err("oversized voice rejected");
    assert!(matches!(error, TelegramError::FileTooLarge));
    assert_error_is_sanitized(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);

    // Zero-byte body is rejected.
    let (base_url, server) =
        start_mock(vec![MockResponse::raw_bytes(200, "audio/ogg", Vec::new())]).await;
    let client = test_client(base_url);
    let error = await_call(
        client.download_file_bytes_capped("voice/empty.ogg", MAX_VOICE_ATTACHMENT_BYTES),
    )
    .await
    .expect_err("empty voice rejected");
    assert!(matches!(error, TelegramError::InvalidResponse(_)));
    assert_error_is_sanitized(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);

    // getFile API errors scrub both token and file_id.
    let (base_url, server) = start_mock(vec![MockResponse::json(
        400,
        json!({
            "ok": false,
            "error_code": 400,
            "description": "bad voice-download-secret test-token file"
        }),
    )])
    .await;
    let client = test_client(base_url);
    let error = await_call(client.get_file("voice-download-secret"))
        .await
        .expect_err("getFile voice error");
    assert_error_is_sanitized(&error, &["voice-download-secret"]);
    assert_eq!(finish_mock(server).await.len(), 1);
}
