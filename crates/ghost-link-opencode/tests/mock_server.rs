use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ghost_link_core::Redacted;
use ghost_link_opencode::{
    CreateSessionRequest, Delivery, InterruptResult, MAX_SESSION_MESSAGE_CURSOR_BYTES,
    MAX_SESSION_MESSAGE_LIMIT, MAX_TRANSCRIPTION_AUDIO_BYTES, ModelInfo, ModelRef, OpencodeClient,
    OpencodeError, PINNED_OPENCODE_VERSION, PermissionDecision, PromptInboxItem, PromptRequest,
    SavedPermission, ServerEvent, ServerInfo, Session, SessionInfo, SessionLocation,
    SessionMessage, SessionMessageKind, SessionMessageOrder, Url, assistant_text,
};
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const TEST_PASSWORD: &str = "not-a-real-password";
const CALL_TIMEOUT: Duration = Duration::from_secs(5);

enum MockBody {
    Fixed(Vec<u8>),
    Chunked(Vec<(Duration, Vec<u8>)>),
}

struct MockResponse {
    status: u16,
    content_type: &'static str,
    headers: Vec<(&'static str, String)>,
    body: MockBody,
}

impl MockResponse {
    fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            content_type: "application/json",
            headers: Vec::new(),
            body: MockBody::Fixed(body.to_string().into_bytes()),
        }
    }

    fn raw(status: u16, content_type: &'static str, body: &str) -> Self {
        Self {
            status,
            content_type,
            headers: Vec::new(),
            body: MockBody::Fixed(body.as_bytes().to_vec()),
        }
    }

    fn empty(status: u16) -> Self {
        Self {
            status,
            content_type: "application/json",
            headers: Vec::new(),
            body: MockBody::Fixed(Vec::new()),
        }
    }

    fn redirect(location: &str) -> Self {
        Self {
            status: 302,
            content_type: "text/plain",
            headers: vec![("Location", location.to_owned())],
            body: MockBody::Fixed(Vec::new()),
        }
    }

    fn stream_chunks(chunks: Vec<(Duration, Vec<u8>)>) -> Self {
        Self {
            status: 200,
            content_type: "text/event-stream",
            headers: Vec::new(),
            body: MockBody::Chunked(chunks),
        }
    }
}

struct CapturedRequest {
    method: String,
    target: String,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

impl CapturedRequest {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).map(String::as_str)
    }

    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).expect("JSON request body")
    }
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
            write_response(&mut stream, &response).await;
            let _ = stream.shutdown().await;
        }
        captured
    });
    let base_url = Url::parse(&format!("http://{addr}/")).expect("parse mock base URL");
    (base_url, handle)
}

async fn start_closing_mock() -> (Url, JoinHandle<usize>) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind closing mock listener");
    let addr = listener.local_addr().expect("closing mock address");
    let handle = tokio::spawn(async move {
        let accept = tokio::time::timeout(CALL_TIMEOUT, listener.accept())
            .await
            .expect("closing mock accept timed out");
        let (mut stream, _) = accept.expect("closing mock accept failed");
        let _ = tokio::time::timeout(CALL_TIMEOUT, read_request(&mut stream)).await;
        drop(stream);
        let second = tokio::time::timeout(Duration::from_millis(200), listener.accept()).await;
        usize::from(second.is_ok())
    });
    let base_url = Url::parse(&format!("http://{addr}/")).expect("parse closing mock URL");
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

    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
        }
    }
    let content_length = headers
        .get("content-length")
        .map_or(0, |value| value.parse().expect("valid Content-Length"));

    let total = header_end + content_length;
    while buffer.len() < total {
        let read = stream.read(&mut chunk).await.expect("read request body");
        assert!(read > 0, "connection closed before request body");
        buffer.extend_from_slice(&chunk[..read]);
    }
    let body = buffer[header_end..total].to_vec();

    CapturedRequest {
        method,
        target,
        headers,
        body,
    }
}

async fn write_response(stream: &mut TcpStream, response: &MockResponse) {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\n",
        response.status,
        reason_phrase(response.status),
        response.content_type
    );
    for (name, value) in &response.headers {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    match &response.body {
        MockBody::Fixed(body) => {
            head.push_str(&format!(
                "Content-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            ));
            stream
                .write_all(head.as_bytes())
                .await
                .expect("write mock response head");
            if !body.is_empty() {
                stream
                    .write_all(body)
                    .await
                    .expect("write mock response body");
            }
            stream.flush().await.expect("flush mock response");
        }
        MockBody::Chunked(chunks) => {
            head.push_str("Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n");
            stream
                .write_all(head.as_bytes())
                .await
                .expect("write mock stream head");
            stream.flush().await.expect("flush mock stream head");
            for (delay, chunk) in chunks {
                if !delay.is_zero() {
                    tokio::time::sleep(*delay).await;
                }
                if chunk.is_empty() {
                    continue;
                }
                let size_line = format!("{:x}\r\n", chunk.len());
                stream
                    .write_all(size_line.as_bytes())
                    .await
                    .expect("write stream chunk size");
                stream.write_all(chunk).await.expect("write stream chunk");
                stream
                    .write_all(b"\r\n")
                    .await
                    .expect("write stream chunk terminator");
                stream.flush().await.expect("flush stream chunk");
            }
            stream
                .write_all(b"0\r\n\r\n")
                .await
                .expect("write stream terminator");
            stream.flush().await.expect("flush stream terminator");
        }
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
        204 => "No Content",
        302 => "Found",
        400 => "Bad Request",
        401 => "Unauthorized",
        404 => "Not Found",
        409 => "Conflict",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        _ => "Error",
    }
}

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/spikes/2026-12-29-opencode-v2.7.0-api/fixtures")
}

fn fixture_text(name: &str) -> String {
    fs::read_to_string(fixtures_dir().join(name)).expect("read fixture")
}

fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&fixture_text(name)).expect("parse fixture JSON")
}

fn expected_authorization() -> String {
    format!(
        "Basic {}",
        STANDARD.encode(format!("opencode:{TEST_PASSWORD}"))
    )
}

fn encoded_auth() -> String {
    STANDARD.encode(format!("opencode:{TEST_PASSWORD}"))
}

fn test_client(base_url: Url) -> OpencodeClient {
    OpencodeClient::new(
        base_url,
        Redacted::new(TEST_PASSWORD.to_owned()),
        Duration::from_secs(2),
    )
    .expect("build test client")
}

fn test_client_with_timeout(base_url: Url, timeout: Duration) -> OpencodeClient {
    OpencodeClient::new(base_url, Redacted::new(TEST_PASSWORD.to_owned()), timeout)
        .expect("build test client")
}

async fn await_call<F: std::future::Future>(future: F) -> F::Output {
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

fn assert_authorized(request: &CapturedRequest) {
    let expected = expected_authorization();
    assert_eq!(request.header("authorization"), Some(expected.as_str()));
    assert!(!request.target.contains(TEST_PASSWORD));
    assert!(!request.target.contains(&encoded_auth()));
    assert!(!request.target.contains("auth_token"));
}

fn assert_json_request(request: &CapturedRequest, method: &str, target: &str) {
    assert_eq!(request.method, method);
    assert_eq!(request.target, target);
    assert_authorized(request);
    let content_type = request.header("content-type").unwrap_or_default();
    assert!(
        content_type.starts_with("application/json"),
        "unexpected Content-Type: {content_type}"
    );
}

fn assert_sanitized_error(error: &OpencodeError, extra_secrets: &[&str]) {
    let encoded = encoded_auth();
    let pair = format!("opencode:{TEST_PASSWORD}");
    let display = format!("{error}");
    let debug = format!("{error:?}");
    for rendered in [&display, &debug] {
        assert!(
            !rendered.contains(TEST_PASSWORD),
            "password leaked: {rendered}"
        );
        assert!(!rendered.contains(&pair), "auth pair leaked: {rendered}");
        assert!(
            !rendered.contains(&encoded),
            "base64 auth leaked: {rendered}"
        );
        assert!(!rendered.contains("http://"), "URL leaked: {rendered}");
        for secret in extra_secrets {
            assert!(!rendered.contains(secret), "secret leaked: {rendered}");
        }
    }
}

#[tokio::test]
async fn health_sends_basic_auth_and_parses_fixture_server_info() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("server-info.json"),
    )])
    .await;
    let client = test_client(base_url);

    let debug = format!("{client:?}");
    assert!(debug.contains("[REDACTED]"));
    assert!(!debug.contains(TEST_PASSWORD));
    assert!(!debug.contains(&encoded_auth()));
    assert!(!debug.contains("http://"));

    let info: ServerInfo = await_call(client.health()).await.expect("health succeeds");
    assert_eq!(info.version, PINNED_OPENCODE_VERSION);
    assert_eq!(info.pid, Some(12_345));
    assert_eq!(info.urls, vec!["http://127.0.0.1:14096"]);
    assert_eq!(info.capabilities.get("persistentPty"), Some(&json!(true)));

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, "/api/info");
    assert!(requests[0].body.is_empty());
    assert_authorized(&requests[0]);
}

#[tokio::test]
async fn health_rejects_html_200_and_non_json_body() {
    let (base_url, server) = start_mock(vec![
        MockResponse::raw(
            200,
            "text/html; charset=utf-8",
            "<!doctype html><html lang=\"en\"><body>SPA</body></html>",
        ),
        MockResponse::raw(200, "application/json", "not valid json"),
    ])
    .await;
    let client = test_client(base_url);

    let error = await_call(client.health())
        .await
        .expect_err("HTML 200 rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => assert!(message.contains("non-JSON")),
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.health())
        .await
        .expect_err("malformed JSON rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => assert!(message.contains("malformed JSON")),
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/info");
        assert_authorized(request);
    }
}

#[tokio::test]
async fn health_rejects_version_mismatch() {
    let mut info = fixture_json("server-info.json");
    info["version"] = json!("2.6.0");
    let (base_url, server) = start_mock(vec![MockResponse::json(200, info)]).await;
    let client = test_client(base_url);

    let error = await_call(client.health())
        .await
        .expect_err("version mismatch");
    match &error {
        OpencodeError::VersionMismatch { expected, actual } => {
            assert_eq!(expected, PINNED_OPENCODE_VERSION);
            assert_eq!(actual, "2.6.0");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn health_maps_401_unauthorized_fixture() {
    let body = fixture_json("auth-unauthorized-401.json")["body"].clone();
    let (base_url, server) = start_mock(vec![MockResponse::json(401, body)]).await;
    let client = test_client(base_url);

    let error = await_call(client.health()).await.expect_err("401 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 401);
            assert_eq!(tag.as_deref(), Some("UnauthorizedError"));
            assert_eq!(message.as_deref(), Some("Authentication required"));
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn create_session_sends_fixture_request_and_parses_fixture_response() {
    let request_json = fixture_json("session-create-request.json");
    let request: CreateSessionRequest =
        serde_json::from_value(request_json.clone()).expect("decode request fixture");
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("session-create-response.json"),
    )])
    .await;
    let client = test_client(base_url);

    let session: Session = await_call(client.create_session(&request))
        .await
        .expect("create session succeeds");
    assert_eq!(session.id, "ses_test_1");
    assert_eq!(session.project_id.as_deref(), Some("proj_test_1"));
    assert_eq!(session.title.as_deref(), Some("Spike session 1"));
    assert_eq!(
        session
            .location
            .as_ref()
            .map(|location| location.directory.as_path()),
        Some(Path::new("/home/test/project"))
    );
    assert_eq!(
        session.time.and_then(|time| time.created),
        Some(1_798_542_339_680)
    );

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_request(&requests[0], "POST", "/api/session");
    assert_eq!(requests[0].json(), request_json);
}

#[tokio::test]
async fn create_session_omits_optional_fields_and_tolerates_minimal_response() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        json!({ "data": { "id": "ses_minimal" } }),
    )])
    .await;
    let client = test_client(base_url);
    let request = CreateSessionRequest {
        id: None,
        location: SessionLocation {
            directory: PathBuf::from("/home/test/project"),
        },
        title: None,
    };

    let session = await_call(client.create_session(&request))
        .await
        .expect("minimal session parses");
    assert_eq!(session.id, "ses_minimal");
    assert!(session.project_id.is_none());
    assert!(session.title.is_none());
    assert!(session.location.is_none());
    assert!(session.time.is_none());

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_request(&requests[0], "POST", "/api/session");
    assert_eq!(
        requests[0].json(),
        json!({ "location": { "directory": "/home/test/project" } })
    );
}

#[tokio::test]
async fn prompt_sends_fixture_shape_and_parses_queue_item() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("prompt-queue-response.json"),
    )])
    .await;
    let client = test_client(base_url);
    let request = PromptRequest {
        id: Some("msg_test_1".to_owned()),
        text: "Hello spike".to_owned(),
        delivery: Delivery::Queue,
        resume: Some(true),
        files: Vec::new(),
    };

    let item: PromptInboxItem = await_call(client.prompt("ses_test_1", &request))
        .await
        .expect("prompt succeeds");
    assert_eq!(item.id, "msg_test_1");
    assert_eq!(item.session_id, "ses_test_1");
    assert_eq!(item.kind, "user");
    assert_eq!(item.delivery, Some(Delivery::Queue));
    assert_eq!(item.payload, json!({ "text": "Hello spike" }));
    assert_eq!(
        item.time.and_then(|time| time.created),
        Some(1_798_542_350_735)
    );

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_request(&requests[0], "POST", "/api/session/ses_test_1/prompt");
    assert_eq!(
        requests[0].json(),
        json!({
            "id": "msg_test_1",
            "text": "Hello spike",
            "delivery": "queue",
            "resume": true
        })
    );
}

#[tokio::test]
async fn prompt_conflict_maps_api_error_and_does_not_retry() {
    let error_shapes = fixture_json("error-shapes.json");
    let (base_url, server) = start_mock(vec![MockResponse::json(
        409,
        error_shapes["prompt_id_conflict_409"].clone(),
    )])
    .await;
    let client = test_client(base_url);
    let request = PromptRequest {
        id: Some("msg_test_1".to_owned()),
        text: "Hello spike".to_owned(),
        delivery: Delivery::Queue,
        resume: None,
        files: Vec::new(),
    };

    let error = await_call(client.prompt("ses_test_1", &request))
        .await
        .expect_err("409 conflict");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 409);
            assert_eq!(tag.as_deref(), Some("ConflictError"));
            assert_eq!(
                message.as_deref(),
                Some("Prompt message ID conflicts with an existing durable record: msg_test_1")
            );
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_request(&requests[0], "POST", "/api/session/ses_test_1/prompt");
    let body = requests[0].json();
    assert_eq!(body["delivery"], "queue");
    assert!(body.get("resume").is_none());
    assert!(body.get("id").is_some());
}

#[tokio::test]
async fn prompt_transport_failure_is_a_single_attempt_and_sanitized() {
    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let request = PromptRequest {
        id: Some("msg_test_1".to_owned()),
        text: "Hello spike".to_owned(),
        delivery: Delivery::Steer,
        resume: Some(false),
        files: Vec::new(),
    };

    let error = await_call(client.prompt("ses_test_1", &request))
        .await
        .expect_err("closed connection is a transport error");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &[]);

    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(second_connections, 0, "prompt must not retry automatically");
}

#[tokio::test]
async fn interrupt_uses_resume_query_for_true_and_false() {
    let fixture = fixture_json("interrupt-events.json");
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, fixture["running_response"].clone()),
        MockResponse::json(200, fixture["idle_response"].clone()),
    ])
    .await;
    let client = test_client(base_url);

    let running: InterruptResult = await_call(client.interrupt("ses_test_2", true))
        .await
        .expect("interrupt running");
    assert!(running.interrupted);
    let idle: InterruptResult = await_call(client.interrupt("ses_test_2", false))
        .await
        .expect("interrupt idle");
    assert!(!idle.interrupted);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(
        requests[0].target,
        "/api/session/ses_test_2/interrupt?resume=true"
    );
    assert_eq!(requests[1].method, "POST");
    assert_eq!(
        requests[1].target,
        "/api/session/ses_test_2/interrupt?resume=false"
    );
    for request in &requests {
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
}

#[tokio::test]
async fn reply_permission_sends_decision_and_accepts_204() {
    let (base_url, server) = start_mock(vec![
        MockResponse::empty(204),
        MockResponse::empty(204),
        MockResponse::empty(204),
    ])
    .await;
    let client = test_client(base_url);
    let decisions = [
        (PermissionDecision::Once, "once"),
        (PermissionDecision::Always, "always"),
        (PermissionDecision::Reject, "reject"),
    ];

    for (decision, _) in decisions {
        await_call(client.reply_permission("ses_perm_1", "per_test_001", decision))
            .await
            .expect("permission reply succeeds");
    }

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 3);
    for (request, (_, wire_decision)) in requests.iter().zip(decisions) {
        assert_json_request(
            request,
            "POST",
            "/api/session/ses_perm_1/permission/per_test_001/reply",
        );
        assert_eq!(request.json(), json!({ "decision": wire_decision }));
    }
}

#[tokio::test]
async fn reply_permission_maps_404_permission_not_found_fixture() {
    let error_shapes = fixture_json("error-shapes.json");
    let (base_url, server) = start_mock(vec![MockResponse::json(
        404,
        error_shapes["permission_not_found_404"].clone(),
    )])
    .await;
    let client = test_client(base_url);

    let error =
        await_call(client.reply_permission("ses_perm_1", "per_test_001", PermissionDecision::Once))
            .await
            .expect_err("404 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 404);
            assert_eq!(tag.as_deref(), Some("PermissionNotFoundError"));
            assert_eq!(
                message.as_deref(),
                Some("Permission request not found: per_test_001")
            );
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn saved_permissions_encodes_directory_query_and_parses_fixture() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("permission-saved-list.json"),
    )])
    .await;
    let client = test_client(base_url);
    let directory = "/home/test/project with space&x";

    let saved: Vec<SavedPermission> = await_call(client.saved_permissions(Path::new(directory)))
        .await
        .expect("saved permissions succeed");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].id, "psv_test_001");
    assert_eq!(saved[0].project_id.as_deref(), Some("proj_test_1"));
    assert_eq!(saved[0].action, "shell");
    assert_eq!(saved[0].resource, "printf *");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "GET");
    assert!(request.body.is_empty());
    assert_authorized(request);
    assert!(
        request.target.starts_with("/api/permission/saved?"),
        "unexpected target: {}",
        request.target
    );
    assert!(
        request.target.contains("location%5Bdirectory%5D="),
        "encoded key missing: {}",
        request.target
    );
    assert!(!request.target.contains(' '), "raw space in target");
    assert!(
        !request.target.contains("&x"),
        "raw ampersand in target: {}",
        request.target
    );

    let parsed =
        Url::parse(&format!("http://127.0.0.1:1{}", request.target)).expect("parse target");
    let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(
        params.get("location[directory]").map(String::as_str),
        Some(directory)
    );
}

#[tokio::test]
async fn delete_saved_permission_sends_delete_and_accepts_204() {
    let (base_url, server) = start_mock(vec![MockResponse::empty(204)]).await;
    let client = test_client(base_url);

    await_call(client.delete_saved_permission("psv_test_001"))
        .await
        .expect("delete saved permission succeeds");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[0].target, "/api/permission/saved/psv_test_001");
    assert!(requests[0].body.is_empty());
    assert_authorized(&requests[0]);
}

#[tokio::test]
async fn reply_form_sends_answer_and_accepts_204() {
    let (base_url, server) = start_mock(vec![MockResponse::empty(204)]).await;
    let client = test_client(base_url);

    await_call(client.reply_form("ses_form_1", "frm_test_001", &json!({ "q0": "Alpha" })))
        .await
        .expect("form reply succeeds");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_json_request(
        &requests[0],
        "POST",
        "/api/session/ses_form_1/form/frm_test_001/reply",
    );
    assert_eq!(requests[0].json(), json!({ "answer": { "q0": "Alpha" } }));
}

#[tokio::test]
async fn reply_form_maps_409_already_settled_fixture() {
    let error_shapes = fixture_json("error-shapes.json");
    let (base_url, server) = start_mock(vec![MockResponse::json(
        409,
        error_shapes["form_already_settled_409"].clone(),
    )])
    .await;
    let client = test_client(base_url);

    let error =
        await_call(client.reply_form("ses_form_1", "frm_test_001", &json!({ "q0": "Alpha" })))
            .await
            .expect_err("409 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 409);
            assert_eq!(tag.as_deref(), Some("FormAlreadySettledError"));
            assert_eq!(
                message.as_deref(),
                Some("Form already settled: frm_test_001")
            );
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn cancel_form_encodes_message_query_and_accepts_204() {
    let (base_url, server) =
        start_mock(vec![MockResponse::empty(204), MockResponse::empty(204)]).await;
    let client = test_client(base_url);

    await_call(client.cancel_form(
        "ses_form_1",
        "frm_test_002",
        Some("Spike cancelled form & more"),
    ))
    .await
    .expect("cancel form with message succeeds");
    await_call(client.cancel_form("ses_form_1", "frm_test_002", None))
        .await
        .expect("cancel form without message succeeds");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "DELETE");
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
    let first = &requests[0];
    assert!(
        first
            .target
            .starts_with("/api/session/ses_form_1/form/frm_test_002?"),
        "unexpected target: {}",
        first.target
    );
    assert!(!first.target.contains(' '), "raw space in target");
    assert!(
        !first.target.contains("&more"),
        "raw ampersand in target: {}",
        first.target
    );
    let parsed = Url::parse(&format!("http://127.0.0.1:1{}", first.target)).expect("parse target");
    let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(
        params.get("message").map(String::as_str),
        Some("Spike cancelled form & more")
    );
    assert_eq!(
        requests[1].target,
        "/api/session/ses_form_1/form/frm_test_002"
    );
}

#[tokio::test]
async fn non_json_error_body_is_sanitized_and_not_echoed() {
    let (base_url, server) = start_mock(vec![MockResponse::raw(
        502,
        "text/html",
        "<html>bad gateway not-a-real-password</html>",
    )])
    .await;
    let client = test_client(base_url);
    let request = CreateSessionRequest {
        id: None,
        location: SessionLocation {
            directory: PathBuf::from("/home/test/project"),
        },
        title: None,
    };

    let error = await_call(client.create_session(&request))
        .await
        .expect_err("502 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 502);
            assert!(tag.is_none());
            assert!(message.is_none());
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &["<html>"]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn redirects_are_not_followed() {
    let (base_url, server) = start_mock(vec![MockResponse::redirect("/api/info")]).await;
    let client = test_client(base_url);

    let error = await_call(client.health())
        .await
        .expect_err("302 is not success");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 302);
            assert!(tag.is_none());
            assert!(message.is_none());
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn unexpected_2xx_for_no_content_endpoint_is_invalid_response() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        json!({ "_tag": "UnexpectedSuccess" }),
    )])
    .await;
    let client = test_client(base_url);

    let error = await_call(client.delete_saved_permission("psv_test_001"))
        .await
        .expect_err("200 where 204 expected");
    match &error {
        OpencodeError::InvalidResponse(message) => assert!(message.contains("expected HTTP 204")),
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn api_error_message_echoing_credentials_is_scrubbed() {
    let encoded = encoded_auth();
    let message = format!("bad {TEST_PASSWORD} opencode:{TEST_PASSWORD} {encoded}");
    let (base_url, server) = start_mock(vec![MockResponse::json(
        401,
        json!({ "_tag": "UnauthorizedError", "message": message }),
    )])
    .await;
    let client = test_client(base_url);

    let error = await_call(client.health()).await.expect_err("401 mapped");
    match &error {
        OpencodeError::Api { message, .. } => {
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"));
            assert!(!message.contains(TEST_PASSWORD));
            assert!(!message.contains(&encoded));
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn event_stream_parses_chunked_fixture_events_and_skips_heartbeats() {
    let raw = fs::read(fixtures_dir().join("sse-text-raw.sse")).expect("read raw SSE fixture");
    let mut chunks = vec![(Duration::ZERO, b": heartbeat\n\n".to_vec())];
    chunks.extend(raw.chunks(37).map(|chunk| (Duration::ZERO, chunk.to_vec())));
    let (base_url, server) = start_mock(vec![MockResponse::stream_chunks(chunks)]).await;
    let client = test_client(base_url);

    let mut stream = await_call(client.event_stream())
        .await
        .expect("event stream opens");
    let mut events: Vec<ServerEvent> = Vec::new();
    loop {
        let next = await_call(stream.next_event()).await.expect("next event");
        let Some(event) = next else {
            break;
        };
        events.push(event);
    }

    let expected: Vec<ServerEvent> = fixture_text("sse-text-events.jsonl")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("parse JSONL event"))
        .collect();
    assert_eq!(events, expected);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, "/api/event");
    assert_eq!(requests[0].header("accept"), Some("text/event-stream"));
    assert!(requests[0].body.is_empty());
    assert_authorized(&requests[0]);
}

#[tokio::test]
async fn event_stream_handles_multiline_data_crlf_split_and_unknown_kind() {
    let full = b"id: 99\r\nevent: custom\r\nretry: 1000\r\ndata: {\"id\":\"evt_custom\",\r\ndata: \"type\":\"future.event\",\"data\":{\"value\":1}}\r\n\r\n".to_vec();
    let split = full
        .windows(2)
        .position(|window| window == b"\r\n")
        .expect("CRLF present")
        + 1;
    let chunks = vec![
        (Duration::ZERO, full[..split].to_vec()),
        (Duration::ZERO, full[split..].to_vec()),
    ];
    let (base_url, server) = start_mock(vec![MockResponse::stream_chunks(chunks)]).await;
    let client = test_client(base_url);

    let mut stream = await_call(client.event_stream())
        .await
        .expect("event stream opens");
    let event = await_call(stream.next_event())
        .await
        .expect("next event")
        .expect("one event");
    assert_eq!(event.id.as_deref(), Some("evt_custom"));
    assert_eq!(event.kind, "future.event");
    assert_eq!(event.data, json!({ "value": 1 }));
    assert!(
        await_call(stream.next_event())
            .await
            .expect("stream end")
            .is_none()
    );
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn event_stream_is_not_limited_by_request_timeout() {
    let chunks = vec![
        (Duration::ZERO, b": heartbeat\n".to_vec()),
        (
            Duration::from_millis(300),
            b"\ndata: {\"type\":\"server.connected\",\"data\":{}}\n\n".to_vec(),
        ),
    ];
    let (base_url, server) = start_mock(vec![MockResponse::stream_chunks(chunks)]).await;
    let client = test_client_with_timeout(base_url, Duration::from_millis(100));

    let mut stream = await_call(client.event_stream())
        .await
        .expect("event stream opens");
    let event = await_call(stream.next_event())
        .await
        .expect("slow stream still yields event")
        .expect("one event");
    assert_eq!(event.kind, "server.connected");
    assert!(
        await_call(stream.next_event())
            .await
            .expect("stream end")
            .is_none()
    );
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn event_stream_rejects_non_sse_200_and_maps_401() {
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "ok": true })),
        MockResponse::json(
            401,
            fixture_json("auth-unauthorized-401.json")["body"].clone(),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let error = match client.event_stream().await {
        Ok(_) => panic!("JSON 200 is not an SSE stream"),
        Err(error) => error,
    };
    match &error {
        OpencodeError::InvalidResponse(message) => assert!(message.contains("non-SSE")),
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let error = match client.event_stream().await {
        Ok(_) => panic!("401 must fail"),
        Err(error) => error,
    };
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 401);
            assert_eq!(tag.as_deref(), Some("UnauthorizedError"));
            assert_eq!(message.as_deref(), Some("Authentication required"));
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 2);
}

#[tokio::test]
async fn event_stream_invalid_json_event_is_an_invalid_response() {
    let chunks = vec![(Duration::ZERO, b"data: not-json\n\n".to_vec())];
    let (base_url, server) = start_mock(vec![MockResponse::stream_chunks(chunks)]).await;
    let client = test_client(base_url);

    let mut stream = await_call(client.event_stream())
        .await
        .expect("event stream opens");
    let error = await_call(stream.next_event())
        .await
        .expect_err("invalid JSON event rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => assert!(message.contains("ServerEvent")),
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn session_messages_gets_fixture_page_with_single_authenticated_request() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("messages-text.json"),
    )])
    .await;
    let client = test_client(base_url);

    let messages: Vec<SessionMessage> = await_call(client.session_messages("ses_test_1"))
        .await
        .expect("session messages succeed");
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].kind, "idle");
    assert_eq!(messages[1].id, "msg_gen_001");
    assert_eq!(
        messages[1].assistant_text().as_deref(),
        Some("MOCK_TEXT: hello from mock")
    );
    assert_eq!(
        assistant_text(&messages).as_deref(),
        Some("MOCK_TEXT: hello from mock")
    );

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, "/api/session/ses_test_1/message");
    assert!(requests[0].body.is_empty());
    assert_authorized(&requests[0]);
}

#[tokio::test]
async fn session_messages_handles_empty_malformed_and_api_errors_without_retry() {
    let echoed = format!("Session {TEST_PASSWORD} not found");
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "data": [] })),
        MockResponse::json(
            200,
            json!({
                "data": [
                    { "id": "  ", "type": "assistant", "content": [] }
                ],
                "cursor": { "previous": null, "next": null }
            }),
        ),
        MockResponse::json(
            200,
            json!({
                "data": [{ "type": "user" }],
                "cursor": { "previous": null, "next": null }
            }),
        ),
        MockResponse::json(
            404,
            json!({
                "_tag": "SessionNotFoundError",
                "sessionID": "ses_missing",
                "message": echoed
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let empty = await_call(client.session_messages("ses_test_1"))
        .await
        .expect("empty list is valid");
    assert!(empty.is_empty());

    let error = await_call(client.session_messages("ses_test_1"))
        .await
        .expect_err("empty message id rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => {
            assert!(message.contains("empty id"), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_messages("ses_test_1"))
        .await
        .expect_err("malformed message rejected");
    assert!(matches!(error, OpencodeError::InvalidResponse(_)));
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_messages("ses_test_1"))
        .await
        .expect_err("404 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 404);
            assert_eq!(tag.as_deref(), Some("SessionNotFoundError"));
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"), "{message}");
            assert!(!message.contains(TEST_PASSWORD), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 4, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/session/ses_test_1/message");
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
}

#[tokio::test]
async fn session_messages_page_follows_cursor_without_order_and_with_same_type() {
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            200,
            json!({
                "data": [
                    { "id": "msg_user_1", "type": "user", "text": "first page" }
                ],
                "cursor": { "previous": null, "next": "next/page=1" }
            }),
        ),
        MockResponse::json(
            200,
            json!({
                "data": [
                    { "id": "msg_user_2", "type": "user", "text": "second page" }
                ],
                "cursor": { "previous": null, "next": null }
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let first = await_call(client.session_messages_page(
        "ses_test_1",
        MAX_SESSION_MESSAGE_LIMIT,
        SessionMessageOrder::Asc,
        Some(SessionMessageKind::User),
        None,
    ))
    .await
    .expect("first message page succeeds");
    assert_eq!(first.messages[0].id, "msg_user_1");
    assert_eq!(first.cursor.previous, None);
    assert_eq!(first.cursor.next.as_deref(), Some("next/page=1"));

    let second = await_call(client.session_messages_page(
        "ses_test_1",
        50,
        SessionMessageOrder::Asc,
        Some(SessionMessageKind::User),
        Some("next/page=1"),
    ))
    .await
    .expect("second message page succeeds");
    assert_eq!(second.messages[0].id, "msg_user_2");
    assert_eq!(second.cursor.next, None);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert!(
            request
                .target
                .starts_with("/api/session/ses_test_1/message?")
        );
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
    let first_target =
        Url::parse(&format!("http://127.0.0.1:1{}", requests[0].target)).expect("parse target");
    let first_params: HashMap<String, String> = first_target.query_pairs().into_owned().collect();
    assert_eq!(
        first_params.get("limit").map(String::as_str),
        Some(MAX_SESSION_MESSAGE_LIMIT.to_string().as_str())
    );
    assert_eq!(first_params.get("order").map(String::as_str), Some("asc"));
    assert_eq!(first_params.get("type").map(String::as_str), Some("user"));
    assert!(!first_params.contains_key("cursor"));

    let second_target =
        Url::parse(&format!("http://127.0.0.1:1{}", requests[1].target)).expect("parse target");
    let second_params: HashMap<String, String> = second_target.query_pairs().into_owned().collect();
    assert_eq!(second_params.get("limit").map(String::as_str), Some("50"));
    assert_eq!(
        second_params.get("cursor").map(String::as_str),
        Some("next/page=1")
    );
    assert_eq!(second_params.get("type").map(String::as_str), Some("user"));
    assert!(!second_params.contains_key("order"));
}

#[tokio::test]
async fn session_messages_page_maps_invalid_cursor_api_error_without_retry() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        400,
        json!({
            "_tag": "InvalidCursorError",
            "message": "Cursor cannot be combined with order"
        }),
    )])
    .await;
    let client = test_client(base_url);

    let error = await_call(client.session_messages_page(
        "ses_test_1",
        2,
        SessionMessageOrder::Desc,
        None,
        Some("cursor-1"),
    ))
    .await
    .expect_err("cursor error mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 400);
            assert_eq!(tag.as_deref(), Some("InvalidCursorError"));
            assert!(
                message
                    .as_deref()
                    .unwrap_or_default()
                    .contains("Cursor cannot be combined with order")
            );
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1, "no automatic retry");
    let parsed =
        Url::parse(&format!("http://127.0.0.1:1{}", requests[0].target)).expect("parse target");
    let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(params.get("limit").map(String::as_str), Some("2"));
    assert_eq!(params.get("cursor").map(String::as_str), Some("cursor-1"));
    assert!(!params.contains_key("order"));
    assert!(!params.contains_key("type"));
}

#[tokio::test]
async fn session_messages_page_validates_local_limits_cursor_and_server_cursor() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        json!({
            "data": [],
            "cursor": { "previous": null, "next": "bad cursor with spaces" }
        }),
    )])
    .await;
    let client = test_client(base_url);

    for (limit, cursor) in [
        (0, None),
        (MAX_SESSION_MESSAGE_LIMIT + 1, None),
        (1, Some("")),
        (1, Some("has space")),
    ] {
        let error = client
            .session_messages_page("ses_test_1", limit, SessionMessageOrder::Asc, None, cursor)
            .await
            .expect_err("invalid local message page request rejected");
        assert!(
            matches!(error, OpencodeError::InvalidRequest(_)),
            "{error:?}"
        );
    }
    let oversized = "a".repeat(MAX_SESSION_MESSAGE_CURSOR_BYTES + 1);
    let error = client
        .session_messages_page(
            "ses_test_1",
            1,
            SessionMessageOrder::Asc,
            None,
            Some(&oversized),
        )
        .await
        .expect_err("oversized cursor rejected");
    assert!(matches!(error, OpencodeError::InvalidRequest(_)));

    let error = await_call(client.session_messages_page(
        "ses_test_1",
        1,
        SessionMessageOrder::Asc,
        None,
        None,
    ))
    .await
    .expect_err("invalid server cursor rejected");
    assert!(matches!(error, OpencodeError::InvalidResponse(_)));
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1, "local validation must not hit network");
    assert_eq!(requests[0].method, "GET");
    assert_authorized(&requests[0]);
}

#[tokio::test]
async fn session_permissions_fetches_fixture_list_with_auth_and_validates_request() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("permission-shell-list.json"),
    )])
    .await;
    let client = test_client(base_url);

    let permissions = await_call(client.session_permissions("ses_perm_1"))
        .await
        .expect("session permissions succeed");
    assert_eq!(permissions.len(), 1);
    assert_eq!(permissions[0].id, "per_test_001");
    assert_eq!(permissions[0].session_id, "ses_perm_1");
    assert_eq!(permissions[0].action, "shell");
    assert_eq!(
        permissions[0].resources,
        vec!["printf 'spike-permission-ok\\n'"]
    );
    assert_eq!(permissions[0].save, vec!["printf *"]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, "/api/session/ses_perm_1/permission");
    assert!(requests[0].body.is_empty());
    assert_authorized(&requests[0]);
}

#[tokio::test]
async fn session_permissions_rejects_malformed_or_mismatched_items_and_scrubs_errors_without_retry()
{
    let echoed = format!(
        "permission list for ses_perm_1 failed with {TEST_PASSWORD} and {}",
        encoded_auth()
    );
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "data": [] })),
        MockResponse::json(
            200,
            json!({
                "data": [{
                    "id": "  ",
                    "sessionID": "ses_perm_1",
                    "action": "shell",
                    "resources": ["ls"],
                    "unknown": true
                }]
            }),
        ),
        MockResponse::json(
            200,
            json!({
                "data": [{
                    "id": "per_a",
                    "sessionID": "ses_other",
                    "action": "shell",
                    "resources": ["ls"]
                }]
            }),
        ),
        MockResponse::json(
            200,
            json!({
                "data": [{
                    "id": "per_a",
                    "sessionID": "ses_perm_1",
                    "action": "shell"
                }]
            }),
        ),
        MockResponse::json(
            500,
            json!({
                "_tag": "InternalError",
                "message": echoed
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let empty = await_call(client.session_permissions("ses_perm_1"))
        .await
        .expect("empty permission list is valid");
    assert!(empty.is_empty());

    let error = await_call(client.session_permissions("ses_perm_1"))
        .await
        .expect_err("blank request id rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => {
            assert!(message.contains("empty id"), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_permissions("ses_perm_1"))
        .await
        .expect_err("mismatched session id rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => {
            assert!(message.contains("mismatched session id"), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_permissions("ses_perm_1"))
        .await
        .expect_err("malformed permission item rejected");
    assert!(matches!(error, OpencodeError::InvalidResponse(_)));
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_permissions("ses_perm_1"))
        .await
        .expect_err("500 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 500);
            assert_eq!(tag.as_deref(), Some("InternalError"));
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"), "{message}");
            assert!(!message.contains(TEST_PASSWORD), "{message}");
            assert!(!message.contains("ses_perm_1"), "{message}");
            assert!(!message.contains(&encoded_auth()), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 5, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/session/ses_perm_1/permission");
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
}

#[tokio::test]
async fn session_forms_fetches_list_with_unknown_fields_and_optional_state() {
    let mut base_form = fixture_json("form-created.json")["data"]["form"].clone();
    base_form["futureField"] = json!({ "nested": ["ignored"] });
    let mut second_form = fixture_json("form-detail-pending.json")["data"].clone();
    second_form["unknownTopLevel"] = json!([1, 2, 3]);
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "data": [base_form, second_form] })),
        MockResponse::json(200, json!({ "data": [] })),
    ])
    .await;
    let client = test_client(base_url);

    let forms = await_call(client.session_forms("ses_form_1"))
        .await
        .expect("session forms succeed");
    assert_eq!(forms.len(), 2);
    assert_eq!(forms[0].id, "frm_test_001");
    assert_eq!(forms[0].session_id, "ses_form_1");
    assert_eq!(forms[0].title, "Questions");
    assert!(forms[0].state.is_none());
    assert_eq!(forms[0].fields[0].key, "q0");
    assert_eq!(forms[1].id, "frm_test_001");
    assert_eq!(
        forms[1].state.as_ref().map(|state| state.status.as_str()),
        Some("pending")
    );

    let empty = await_call(client.session_forms("ses_form_1"))
        .await
        .expect("empty form list is valid");
    assert!(empty.is_empty());

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/session/ses_form_1/form");
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
}

#[tokio::test]
async fn session_forms_rejects_unsafe_or_mismatched_items_and_scrubs_errors_without_retry() {
    let echoed = format!(
        "form list for ses_form_1 failed with {TEST_PASSWORD} and {}",
        encoded_auth()
    );
    let (base_url, server) = start_mock(vec![
        MockResponse::json(
            200,
            json!({
                "data": [{
                    "id": "../frm_bad",
                    "sessionID": "ses_form_1",
                    "title": "Bad",
                    "fields": []
                }]
            }),
        ),
        MockResponse::json(
            200,
            json!({
                "data": [{
                    "id": "frm_other",
                    "sessionID": "ses_other",
                    "title": "Other",
                    "fields": []
                }]
            }),
        ),
        MockResponse::json(
            200,
            json!({
                "data": [{
                    "id": "frm_test_001",
                    "sessionID": "ses_form_1"
                }]
            }),
        ),
        MockResponse::json(200, json!({ "data": {} })),
        MockResponse::json(
            500,
            json!({
                "_tag": "InternalError",
                "message": echoed
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let error = await_call(client.session_forms("ses_form_1"))
        .await
        .expect_err("unsafe form id rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => {
            assert!(message.contains("invalid id"), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_forms("ses_form_1"))
        .await
        .expect_err("mismatched session id rejected");
    match &error {
        OpencodeError::InvalidResponse(message) => {
            assert!(message.contains("mismatched session id"), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_forms("ses_form_1"))
        .await
        .expect_err("malformed form item rejected");
    assert!(matches!(error, OpencodeError::InvalidResponse(_)));
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_forms("ses_form_1"))
        .await
        .expect_err("malformed form envelope rejected");
    assert!(matches!(error, OpencodeError::InvalidResponse(_)));
    assert_sanitized_error(&error, &[]);

    let error = await_call(client.session_forms("ses_form_1"))
        .await
        .expect_err("500 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 500);
            assert_eq!(tag.as_deref(), Some("InternalError"));
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"), "{message}");
            assert!(!message.contains(TEST_PASSWORD), "{message}");
            assert!(!message.contains("ses_form_1"), "{message}");
            assert!(!message.contains(&encoded_auth()), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 5, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/session/ses_form_1/form");
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
}

#[tokio::test]
async fn session_confirmation_list_transport_failures_are_single_attempt_and_sanitized() {
    for method in ["permissions", "forms"] {
        let (base_url, server) = start_closing_mock().await;
        let client = test_client(base_url);
        let error = if method == "permissions" {
            await_call(client.session_permissions("ses_perm_1"))
                .await
                .expect_err("closed connection is a transport error")
        } else {
            await_call(client.session_forms("ses_form_1"))
                .await
                .expect_err("closed connection is a transport error")
        };
        assert!(matches!(error, OpencodeError::Transport(_)));
        assert_sanitized_error(&error, &[]);
        let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
            .await
            .expect("closing mock timed out")
            .expect("closing mock task panicked");
        assert_eq!(
            second_connections, 0,
            "{method} must not retry automatically"
        );
    }
}

#[tokio::test]
async fn active_sessions_parses_idle_and_running_maps_with_basic_auth() {
    let restart = fixture_json("restart-reconcile.json");
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, restart["after_restart"]["session_active"].clone()),
        MockResponse::json(
            200,
            json!({
                "data": {
                    "ses_test_2": { "type": "running" },
                    "ses_test_1": { "type": "running" }
                }
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let idle = await_call(client.active_sessions())
        .await
        .expect("empty active map");
    assert!(idle.is_empty());

    let running = await_call(client.active_sessions())
        .await
        .expect("running active map");
    assert_eq!(running, ["ses_test_1", "ses_test_2"]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/session/active");
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
}

#[tokio::test]
async fn active_sessions_rejects_malformed_maps_and_maps_api_errors() {
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "data": { "": { "type": "running" } } })),
        MockResponse::json(200, json!({ "data": { "ses_x": { "type": "paused" } } })),
        MockResponse::json(200, json!({ "data": { "ses_x": {} } })),
        MockResponse::json(200, json!({ "data": [] })),
        MockResponse::json(
            401,
            fixture_json("auth-unauthorized-401.json")["body"].clone(),
        ),
    ])
    .await;
    let client = test_client(base_url);

    for expected in [
        "empty session id",
        "unsupported session state",
        "expected JSON",
        "expected JSON",
    ] {
        let error = await_call(client.active_sessions())
            .await
            .expect_err("malformed active map rejected");
        match &error {
            OpencodeError::InvalidResponse(message) => {
                assert!(message.contains(expected), "missing {expected}: {message}");
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert_sanitized_error(&error, &[]);
    }

    let error = await_call(client.active_sessions())
        .await
        .expect_err("401 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 401);
            assert_eq!(tag.as_deref(), Some("UnauthorizedError"));
            assert_eq!(message.as_deref(), Some("Authentication required"));
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 5, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/session/active");
        assert!(request.body.is_empty());
        assert_authorized(request);
    }
}

#[tokio::test]
async fn read_method_transport_failures_are_single_attempt_and_sanitized() {
    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let error = await_call(client.session_messages("ses_test_1"))
        .await
        .expect_err("closed connection is a transport error");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &[]);
    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(
        second_connections, 0,
        "session_messages must not retry automatically"
    );

    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let error = await_call(client.active_sessions())
        .await
        .expect_err("closed connection is a transport error");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &[]);
    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(
        second_connections, 0,
        "active_sessions must not retry automatically"
    );
}

#[tokio::test]
async fn list_sessions_encodes_trusted_directory_query_and_parses_fixture() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("session-list-response.json"),
    )])
    .await;
    let client = test_client(base_url);
    let directory = "/home/test/project with space&x";

    let sessions: Vec<SessionInfo> = await_call(client.list_sessions(Path::new(directory), 10))
        .await
        .expect("list sessions succeeds");
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].id, "ses_test_2");
    assert_eq!(sessions[0].title.as_deref(), Some("Spike session 2"));
    assert_eq!(
        sessions[0]
            .location
            .as_ref()
            .map(|location| location.directory.as_path()),
        Some(Path::new("/home/test/project"))
    );
    assert_eq!(
        sessions[0].time.and_then(|time| time.updated),
        Some(1_798_542_394_790)
    );
    assert_eq!(sessions[1].id, "ses_test_1");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "GET");
    assert!(request.body.is_empty());
    assert_authorized(request);
    assert!(
        request.target.starts_with("/api/session?"),
        "unexpected target: {}",
        request.target
    );
    assert!(!request.target.contains(' '), "raw space in target");
    assert!(
        !request.target.contains("&x"),
        "raw ampersand in target: {}",
        request.target
    );
    let parsed =
        Url::parse(&format!("http://127.0.0.1:1{}", request.target)).expect("parse target");
    let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(params.get("directory").map(String::as_str), Some(directory));
    assert_eq!(params.get("limit").map(String::as_str), Some("10"));
    assert_eq!(params.get("order").map(String::as_str), Some("desc"));
    assert_eq!(params.get("parentID").map(String::as_str), Some("null"));
}

#[tokio::test]
async fn list_sessions_rejects_malformed_shapes_and_scrubs_errors_without_retry() {
    let directory = "/home/test/project with space&x";
    let echoed = format!("failed listing {directory} with {TEST_PASSWORD}");
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "data": "not-an-array" })),
        MockResponse::json(200, json!({ "data": [{ "title": "missing id" }] })),
        MockResponse::json(200, json!({ "data": [{ "id": "  " }] })),
        MockResponse::json(500, json!({ "_tag": "InternalError", "message": echoed })),
    ])
    .await;
    let client = test_client(base_url);

    for _ in 0..3 {
        let error = await_call(client.list_sessions(Path::new(directory), 5))
            .await
            .expect_err("malformed list response rejected");
        match &error {
            OpencodeError::InvalidResponse(_) => {}
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert_sanitized_error(&error, &[directory]);
    }

    let error = await_call(client.list_sessions(Path::new(directory), 5))
        .await
        .expect_err("API error mapped and scrubbed");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 500);
            assert_eq!(tag.as_deref(), Some("InternalError"));
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"), "{message}");
            assert!(!message.contains(directory), "{message}");
            assert!(!message.contains(TEST_PASSWORD), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[directory]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 4, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert!(request.target.starts_with("/api/session?"));
        assert_authorized(request);
    }
}

#[tokio::test]
async fn get_session_fetches_typed_session_and_rejects_bad_responses() {
    let fixture = fixture_json("session-create-response.json");
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, fixture.clone()),
        MockResponse::json(200, json!({ "data": { "id": "ses_other" } })),
        MockResponse::json(200, json!({ "data": { "id": "  " } })),
        MockResponse::json(200, json!({ "data": [] })),
        MockResponse::json(
            404,
            json!({
                "_tag": "SessionNotFoundError",
                "message": format!("missing session {TEST_PASSWORD}")
            }),
        ),
    ])
    .await;
    let client = test_client(base_url);

    let session: SessionInfo = await_call(client.get_session("ses_test_1"))
        .await
        .expect("get session succeeds");
    assert_eq!(session.id, "ses_test_1");
    assert_eq!(session.title.as_deref(), Some("Spike session 1"));
    assert_eq!(session.model, None);
    assert_eq!(
        session
            .location
            .as_ref()
            .map(|location| location.directory.as_path()),
        Some(Path::new("/home/test/project"))
    );

    for _ in 0..3 {
        let error = await_call(client.get_session("ses_test_1"))
            .await
            .expect_err("bad response rejected");
        match &error {
            OpencodeError::InvalidResponse(_) => {}
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert_sanitized_error(&error, &[]);
    }

    let error = await_call(client.get_session("ses_test_1"))
        .await
        .expect_err("404 mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 404);
            assert_eq!(tag.as_deref(), Some("SessionNotFoundError"));
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"), "{message}");
            assert!(!message.contains(TEST_PASSWORD), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 5, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert_eq!(request.target, "/api/session/ses_test_1");
        assert_authorized(request);
    }
}

#[tokio::test]
async fn get_session_surfaces_optional_model_ref() {
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        json!({
            "data": {
                "id": "ses_model",
                "location": { "directory": "/home/test/project" },
                "model": { "id": "mock-model", "providerID": "mockmock", "variant": "high" }
            }
        }),
    )])
    .await;
    let client = test_client(base_url);

    let session: SessionInfo = await_call(client.get_session("ses_model"))
        .await
        .expect("get session with model succeeds");
    assert_eq!(session.id, "ses_model");
    assert_eq!(
        session.model,
        Some(ModelRef {
            id: "mock-model".to_owned(),
            provider_id: "mockmock".to_owned(),
            variant: Some("high".to_owned()),
        })
    );

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "GET");
    assert_eq!(requests[0].target, "/api/session/ses_model");
    assert_authorized(&requests[0]);
}

#[tokio::test]
async fn list_models_encodes_trusted_directory_query_and_parses_catalog() {
    let directory = "/home/test/project with space&x";
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        json!({
            "location": { "directory": directory },
            "data": [
                {
                    "id": "mockmock/mock-model",
                    "modelID": "mock-model",
                    "providerID": "mockmock",
                    "name": "Mock Model",
                    "capabilities": { "toolcall": true, "reasoning": true },
                    "variants": [{ "id": "low" }, { "id": "medium" }, { "id": "high" }],
                    "time": { "released": 1_798_542_339_680u64 },
                    "cost": { "input": 0, "output": 0 },
                    "status": "active",
                    "enabled": true,
                    "limit": { "context": 64_000, "output": 4_096 },
                    "unknownFutureField": { "nested": [1, 2, 3] }
                },
                {
                    "id": "other/disabled",
                    "modelID": "disabled",
                    "providerID": "other",
                    "name": "Disabled Model",
                    "status": "deprecated",
                    "enabled": false
                },
                {
                    "id": "minimal/minimal",
                    "modelID": "minimal",
                    "providerID": "minimal"
                }
            ]
        }),
    )])
    .await;
    let client = test_client(base_url);

    let models: Vec<ModelInfo> = await_call(client.list_models(Path::new(directory)))
        .await
        .expect("list models succeeds");
    assert_eq!(models.len(), 3);
    assert_eq!(models[0].id, "mockmock/mock-model");
    assert_eq!(models[0].model_id, "mock-model");
    assert_eq!(models[0].provider_id, "mockmock");
    assert_eq!(models[0].name.as_deref(), Some("Mock Model"));
    assert_eq!(models[0].enabled, Some(true));
    assert_eq!(models[0].status.as_deref(), Some("active"));
    assert_eq!(models[0].variants, vec!["low", "medium", "high"]);
    assert_eq!(models[1].id, "other/disabled");
    assert_eq!(models[1].enabled, Some(false));
    assert_eq!(models[1].status.as_deref(), Some("deprecated"));
    assert!(models[1].variants.is_empty());
    assert_eq!(models[2].name, None);
    assert_eq!(models[2].enabled, None);
    assert_eq!(models[2].status, None);
    assert!(models[2].variants.is_empty());

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "GET");
    assert!(request.body.is_empty());
    assert_authorized(request);
    assert!(
        request.target.starts_with("/api/model?"),
        "unexpected target: {}",
        request.target
    );
    assert!(!request.target.contains(' '), "raw space in target");
    assert!(
        !request.target.contains("&x"),
        "raw ampersand in target: {}",
        request.target
    );
    let parsed =
        Url::parse(&format!("http://127.0.0.1:1{}", request.target)).expect("parse target");
    let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
    assert_eq!(
        params.get("location[directory]").map(String::as_str),
        Some(directory)
    );
    assert_eq!(params.get("types").map(String::as_str), Some("chat"));
}

#[tokio::test]
async fn list_models_rejects_malformed_shapes_and_scrubs_errors_without_retry() {
    let directory = "/home/test/project with space&x";
    let echoed = format!("failed listing {directory} with {TEST_PASSWORD}");
    let long_id = "m".repeat(257);
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "data": "not-an-array" })),
        MockResponse::json(200, json!({ "data": [{ "id": "m", "modelID": "m" }] })),
        MockResponse::json(
            200,
            json!({ "data": [{ "id": "  ", "modelID": "m", "providerID": "p" }] }),
        ),
        MockResponse::json(
            200,
            json!({ "data": [{ "id": "m", "modelID": "m", "providerID": "p/q" }] }),
        ),
        MockResponse::json(
            200,
            json!({ "data": [{ "id": "m", "modelID": "../m", "providerID": "p" }] }),
        ),
        MockResponse::json(
            200,
            json!({ "data": [{ "id": long_id, "modelID": "m", "providerID": "p" }] }),
        ),
        MockResponse::json(200, json!({ "data": {} })),
        MockResponse::json(500, json!({ "_tag": "InternalError", "message": echoed })),
    ])
    .await;
    let client = test_client(base_url);

    for _ in 0..7 {
        let error = await_call(client.list_models(Path::new(directory)))
            .await
            .expect_err("malformed model list rejected");
        match &error {
            OpencodeError::InvalidResponse(_) => {}
            other => panic!("unexpected error variant: {other:?}"),
        }
        assert_sanitized_error(&error, &[directory]);
    }

    let error = await_call(client.list_models(Path::new(directory)))
        .await
        .expect_err("API error mapped and scrubbed");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 500);
            assert_eq!(tag.as_deref(), Some("InternalError"));
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"), "{message}");
            assert!(!message.contains(directory), "{message}");
            assert!(!message.contains(TEST_PASSWORD), "{message}");
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &[directory]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 8, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert!(request.target.starts_with("/api/model?"));
        assert_authorized(request);
    }
}

#[tokio::test]
async fn set_session_model_posts_model_json_and_expects_204() {
    let (base_url, server) =
        start_mock(vec![MockResponse::empty(204), MockResponse::empty(204)]).await;
    let client = test_client(base_url);
    let plain = ModelRef {
        id: "mock-model".to_owned(),
        provider_id: "mockmock".to_owned(),
        variant: None,
    };
    let variant = ModelRef {
        id: "claude-sonnet".to_owned(),
        provider_id: "anthropic".to_owned(),
        variant: Some("high".to_owned()),
    };

    await_call(client.set_session_model("ses_test_1", &plain))
        .await
        .expect("set model succeeds");
    await_call(client.set_session_model("ses_test_1", &variant))
        .await
        .expect("set model with variant succeeds");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 2);
    for request in &requests {
        assert_json_request(request, "POST", "/api/session/ses_test_1/model");
    }
    let first = requests[0].json();
    assert_eq!(
        first,
        json!({ "model": { "id": "mock-model", "providerID": "mockmock" } })
    );
    assert!(first["model"].get("variant").is_none());
    assert_eq!(
        requests[1].json(),
        json!({
            "model": {
                "id": "claude-sonnet",
                "providerID": "anthropic",
                "variant": "high"
            }
        })
    );
}

#[tokio::test]
async fn set_session_model_rejects_bad_status_and_scrubs_model_values_without_retry() {
    let model = ModelRef {
        id: "mock-model".to_owned(),
        provider_id: "mockmock".to_owned(),
        variant: Some("high".to_owned()),
    };
    let echoed = format!("bad model mock-model mockmock high mockmock/mock-model {TEST_PASSWORD}");
    let (base_url, server) = start_mock(vec![
        MockResponse::empty(200),
        MockResponse::json(400, json!({ "_tag": "BadRequestError", "message": echoed })),
        MockResponse::empty(500),
    ])
    .await;
    let client = test_client(base_url);

    let error = await_call(client.set_session_model("ses_test_1", &model))
        .await
        .expect_err("200 without 204 rejected");
    assert!(matches!(error, OpencodeError::InvalidResponse(_)));
    assert_sanitized_error(&error, &["mock-model", "mockmock", "high"]);

    let error = await_call(client.set_session_model("ses_test_1", &model))
        .await
        .expect_err("API error mapped");
    match &error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            assert_eq!(*status, 400);
            assert_eq!(tag.as_deref(), Some("BadRequestError"));
            let message = message.as_deref().unwrap_or_default();
            assert!(message.contains("[REDACTED]"), "{message}");
            for leaked in ["mock-model", "mockmock", "high"] {
                assert!(!message.contains(leaked), "model value leaked: {message}");
            }
        }
        other => panic!("unexpected error variant: {other:?}"),
    }
    assert_sanitized_error(&error, &["mock-model", "mockmock", "high"]);

    let error = await_call(client.set_session_model("ses_test_1", &model))
        .await
        .expect_err("500 mapped");
    assert!(matches!(error, OpencodeError::Api { status: 500, .. }));
    assert_sanitized_error(&error, &["mock-model", "mockmock", "high"]);

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 3, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/session/ses_test_1/model");
        assert_authorized(request);
    }
}

#[tokio::test]
async fn set_session_model_and_list_models_transport_failures_are_single_attempt() {
    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let model = ModelRef {
        id: "mock-model".to_owned(),
        provider_id: "mockmock".to_owned(),
        variant: None,
    };
    let error = await_call(client.set_session_model("ses_test_1", &model))
        .await
        .expect_err("closing mock fails");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &["mock-model", "mockmock"]);
    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(
        second_connections, 0,
        "set_session_model must not retry automatically"
    );

    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let error = await_call(client.list_models(Path::new("/home/test/project")))
        .await
        .expect_err("closing mock fails");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &["/home/test/project"]);
    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(
        second_connections, 0,
        "list_models must not retry automatically"
    );
}

#[tokio::test]
async fn session_list_and_get_transport_failures_are_single_attempt_and_sanitized() {
    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let error = await_call(client.list_sessions(Path::new("/home/test/project"), 5))
        .await
        .expect_err("closing mock fails");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &["/home/test/project"]);
    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(
        second_connections, 0,
        "list_sessions must not retry automatically"
    );

    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let error = await_call(client.get_session("ses_test_1"))
        .await
        .expect_err("closing mock fails");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &[]);
    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(
        second_connections, 0,
        "get_session must not retry automatically"
    );
}

#[tokio::test]
async fn prompt_with_image_file_sends_data_url_name_and_scrubs_errors() {
    use ghost_link_core::ImageMime;
    use ghost_link_opencode::{PromptInputFile, PromptRequest};

    let png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 9, 8, 7];
    let file = PromptInputFile::image_from_bytes(ImageMime::Png, &png);
    assert_eq!(
        file.uri,
        format!("data:image/png;base64,{}", STANDARD.encode(&png))
    );
    assert_eq!(file.name.as_deref(), Some("image.png"));
    let request = PromptRequest {
        id: Some("msg_img_1".to_owned()),
        text: "describe this screenshot".to_owned(),
        delivery: Delivery::Queue,
        resume: Some(true),
        files: vec![file.clone()],
    };
    let debug = format!("{request:?}");
    assert!(!debug.contains("describe this screenshot"), "{debug}");
    assert!(!debug.contains(STANDARD.encode(&png).as_str()), "{debug}");
    assert!(!debug.contains("image.png"), "{debug}");
    assert!(debug.contains("[REDACTED]"), "{debug}");

    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("prompt-queue-response.json"),
    )])
    .await;
    let client = test_client(base_url);
    let _ = await_call(client.prompt("ses_test_1", &request))
        .await
        .expect("prompt with image succeeds");
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].json().get("files"),
        Some(&json!([{ "uri": file.uri, "name": "image.png" }]))
    );
    assert_eq!(requests[0].json()["text"], "describe this screenshot");

    let payload = STANDARD.encode(&png);
    let error_body = json!({
        "tag": "BadRequestError",
        "message": format!(
            "bad prompt describe this screenshot {} image.png",
            file.uri
        )
    });
    let (base_url, server) = start_mock(vec![MockResponse::json(400, error_body)]).await;
    let client = test_client(base_url);
    let error = await_call(client.prompt("ses_test_1", &request))
        .await
        .expect_err("api error");
    let rendered = format!("{error} {error:?}");
    for secret in [
        "describe this screenshot",
        file.uri.as_str(),
        payload.as_str(),
        "image.png",
    ] {
        assert!(!rendered.contains(secret), "secret leaked: {rendered}");
    }
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn prompt_with_ten_numbered_images_preserves_order_and_rejects_eleven() {
    use ghost_link_core::ImageMime;
    use ghost_link_opencode::{MAX_PROMPT_FILES, PromptInputFile, PromptRequest};

    assert_eq!(MAX_PROMPT_FILES, 10);
    let mut files = Vec::new();
    let mut payloads = Vec::new();
    for index in 0..MAX_PROMPT_FILES {
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
        png.push(index as u8);
        png.extend_from_slice(&[1, 2, 3]);
        let file = PromptInputFile::image_from_bytes_numbered(ImageMime::Png, &png, index + 1);
        assert_eq!(
            file.name.as_deref(),
            Some(format!("image-{}.png", index + 1).as_str())
        );
        payloads.push((STANDARD.encode(&png), format!("image-{}.png", index + 1)));
        files.push(file);
    }
    let request = PromptRequest {
        id: Some("msg_album_10".to_owned()),
        text: "compare ten images".to_owned(),
        delivery: Delivery::Queue,
        resume: Some(true),
        files: files.clone(),
    };
    let debug = format!("{request:?}");
    assert!(!debug.contains("compare ten images"), "{debug}");
    assert!(
        !debug.contains(STANDARD.encode(&files[0].uri).as_str()),
        "{debug}"
    );
    for file in &files {
        assert!(!debug.contains(file.uri.as_str()), "{debug}");
        if let Some(name) = file.name.as_deref() {
            assert!(!debug.contains(name), "{debug}");
        }
    }

    let expected_files: Vec<Value> = files
        .iter()
        .map(|file| json!({ "uri": file.uri, "name": file.name }))
        .collect();
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        fixture_json("prompt-queue-response.json"),
    )])
    .await;
    let client = test_client(base_url);
    await_call(client.prompt("ses_test_1", &request))
        .await
        .expect("ten image prompt succeeds");
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].json()["files"], json!(expected_files));
    for (index, (_, name)) in payloads.iter().enumerate() {
        assert_eq!(requests[0].json()["files"][index]["name"], json!(name));
    }

    // Error responses echoing any payload/name are fully scrubbed.
    let mut echoed = "bad prompt compare ten images".to_owned();
    for (payload, name) in &payloads {
        echoed.push_str(&format!(" data:image/png;base64,{payload} {name}"));
    }
    let error_body = json!({ "tag": "BadRequestError", "message": echoed });
    let (base_url, server) = start_mock(vec![MockResponse::json(400, error_body)]).await;
    let client = test_client(base_url);
    let error = await_call(client.prompt("ses_test_1", &request))
        .await
        .expect_err("api error");
    let rendered = format!("{error} {error:?}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
    assert!(!rendered.contains("compare ten images"), "{rendered}");
    for (payload, name) in &payloads {
        assert!(!rendered.contains(payload), "base64 leaked: {rendered}");
        assert!(!rendered.contains(name), "name leaked: {rendered}");
    }
    assert_eq!(finish_mock(server).await.len(), 1);

    // Eleven files are rejected before any network call.
    let mut too_many = request.clone();
    too_many.files = vec![files[0].clone(); MAX_PROMPT_FILES + 1];
    let (base_url, server) = start_mock(vec![]).await;
    let client = test_client(base_url);
    let error = await_call(client.prompt("ses_test_1", &too_many))
        .await
        .expect_err("eleven files rejected");
    assert!(matches!(error, OpencodeError::InvalidRequest(_)));
    assert!(finish_mock(server).await.is_empty());
}

fn ogg_opus_fixture() -> Vec<u8> {
    let mut bytes = b"OggS".to_vec();
    bytes.extend_from_slice(&[0u8; 24]);
    bytes.extend_from_slice(b"OpusHead");
    bytes.extend_from_slice(&[1u8; 16]);
    bytes
}

fn transcription_model() -> ModelRef {
    ModelRef {
        id: "audio-model".to_owned(),
        provider_id: "mockmock".to_owned(),
        variant: None,
    }
}

#[tokio::test]
async fn list_models_parses_type_and_audio_capabilities_tolerantly() {
    let directory = "/home/test/project";
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        json!({
            "data": [
                {
                    "id": "mockmock/audio-chat",
                    "modelID": "audio-chat",
                    "providerID": "mockmock",
                    "type": "chat",
                    "capabilities": {
                        "input": ["text", "image", "audio"],
                        "output": ["text"],
                        "tools": true
                    },
                    "enabled": true
                },
                {
                    "id": "mockmock/transcribe",
                    "modelID": "transcribe",
                    "providerID": "mockmock",
                    "type": "transcription",
                    "capabilities": { "input": ["audio"] }
                },
                {
                    "id": "mockmock/text-only",
                    "modelID": "text-only",
                    "providerID": "mockmock",
                    "type": "chat",
                    "capabilities": { "input": ["text"] }
                },
                {
                    "id": "mockmock/malformed",
                    "modelID": "malformed",
                    "providerID": "mockmock",
                    "type": ["chat"],
                    "capabilities": { "input": "audio" }
                },
                {
                    "id": "mockmock/unknown",
                    "modelID": "unknown",
                    "providerID": "mockmock",
                    "type": "embedding",
                    "capabilities": { "input": ["audio", 5, null, "audio"] }
                }
            ]
        }),
    )])
    .await;
    let client = test_client(base_url);
    let models = await_call(client.list_models(Path::new(directory)))
        .await
        .expect("list models succeeds");
    assert_eq!(models.len(), 5);
    assert_eq!(models[0].kind.as_deref(), Some("chat"));
    assert_eq!(models[0].input, vec!["text", "image", "audio"]);
    assert!(models[0].is_chat_or_transcription_type());
    assert!(models[0].supports_audio_input());
    assert!(models[0].supports_voice_transcription());
    assert_eq!(models[1].kind.as_deref(), Some("transcription"));
    assert!(models[1].supports_voice_transcription());
    assert!(!models[2].supports_audio_input());
    assert!(!models[2].supports_voice_transcription());
    assert_eq!(models[3].kind, None);
    assert!(models[3].input.is_empty());
    assert!(!models[3].supports_voice_transcription());
    assert_eq!(models[4].kind.as_deref(), Some("embedding"));
    assert_eq!(models[4].input, vec!["audio"]);
    assert!(!models[4].is_chat_or_transcription_type());
    assert!(!models[4].supports_voice_transcription());
    assert_eq!(finish_mock(server).await.len(), 1);
}

#[tokio::test]
async fn validate_transcription_model_is_location_scoped_audio_capable_and_fail_safe() {
    let directory = "/home/test/project with space&x";
    let model = transcription_model();
    let valid = json!({
        "id": "mockmock/audio-model",
        "modelID": "audio-model",
        "providerID": "mockmock",
        "type": "chat",
        "capabilities": { "input": ["text", "audio"] },
        "enabled": true
    });
    let transcription = json!({
        "id": "mockmock/audio-model",
        "modelID": "audio-model",
        "providerID": "mockmock",
        "type": "transcription",
        "capabilities": { "input": ["audio"] }
    });
    let non_audio = json!({
        "id": "mockmock/audio-model",
        "modelID": "audio-model",
        "providerID": "mockmock",
        "type": "chat",
        "capabilities": { "input": ["text", "image"] },
        "enabled": true
    });
    let wrong_type = json!({
        "id": "mockmock/audio-model",
        "modelID": "audio-model",
        "providerID": "mockmock",
        "type": "embedding",
        "capabilities": { "input": ["audio"] },
        "enabled": true
    });
    let disabled = json!({
        "id": "mockmock/audio-model",
        "modelID": "audio-model",
        "providerID": "mockmock",
        "type": "chat",
        "capabilities": { "input": ["audio"] },
        "enabled": false
    });
    let other_model = json!({
        "id": "mockmock/other",
        "modelID": "other",
        "providerID": "mockmock",
        "type": "chat",
        "capabilities": { "input": ["audio"] },
        "enabled": true
    });
    let responses = vec![
        MockResponse::json(200, json!({ "data": [valid] })),
        MockResponse::json(200, json!({ "data": [transcription] })),
        MockResponse::json(200, json!({ "data": [non_audio] })),
        MockResponse::json(200, json!({ "data": [wrong_type] })),
        MockResponse::json(200, json!({ "data": [disabled] })),
        MockResponse::json(200, json!({ "data": [other_model] })),
        MockResponse::json(200, json!({ "data": "not-an-array" })),
        MockResponse::json(
            500,
            json!({ "_tag": "InternalError", "message": "catalog failed" }),
        ),
        MockResponse::raw(200, "application/json", "not-json"),
    ];
    let (base_url, server) = start_mock(responses).await;
    let client = test_client(base_url);

    for expected in [true, true, false, false, false, false, false, false, false] {
        assert_eq!(
            client
                .validate_transcription_model(Path::new(directory), &model)
                .await,
            expected
        );
    }
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 9, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "GET");
        assert!(request.target.starts_with("/api/model?"));
        assert_authorized(request);
        let parsed =
            Url::parse(&format!("http://127.0.0.1:1{}", request.target)).expect("parse target");
        let params: HashMap<String, String> = parsed.query_pairs().into_owned().collect();
        assert_eq!(
            params.get("location[directory]").map(String::as_str),
            Some(directory)
        );
        assert_eq!(params.get("types").map(String::as_str), Some("chat"));
    }

    // Invalid refs and variant-bearing refs fail closed without a network call.
    let (base_url, server) = start_mock(vec![]).await;
    let client = test_client(base_url);
    for invalid in [
        ModelRef {
            id: "".to_owned(),
            provider_id: "mockmock".to_owned(),
            variant: None,
        },
        ModelRef {
            id: "audio-model".to_owned(),
            provider_id: "bad/provider".to_owned(),
            variant: None,
        },
        ModelRef {
            id: "audio-model".to_owned(),
            provider_id: "mockmock".to_owned(),
            variant: Some("high".to_owned()),
        },
    ] {
        assert!(
            !client
                .validate_transcription_model(Path::new(directory), &invalid)
                .await
        );
    }
    assert!(finish_mock(server).await.is_empty());
}

#[tokio::test]
async fn transcribe_audio_posts_expected_json_trims_and_tolerates_extra_fields() {
    let audio = ogg_opus_fixture();
    let encoded = STANDARD.encode(&audio);
    let (base_url, server) = start_mock(vec![MockResponse::json(
        200,
        json!({
            "data": {
                "text": "  Hello voice transcript \n",
                "language": "en",
                "extra": { "ignored": true }
            },
            "metadata": { "ignored": true }
        }),
    )])
    .await;
    let client = test_client(base_url);
    let model = transcription_model();

    let transcript = await_call(client.transcribe_audio(&model, &audio))
        .await
        .expect("transcription succeeds");
    assert_eq!(transcript, "Hello voice transcript");

    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);
    let request = &requests[0];
    assert_eq!(request.method, "POST");
    assert_eq!(request.target, "/api/experimental/generate/transcription");
    assert_authorized(request);
    let content_type = request.header("content-type").unwrap_or_default();
    assert!(
        content_type.starts_with("application/json"),
        "{content_type}"
    );
    assert_eq!(
        request.json(),
        json!({
            "model": { "providerID": "mockmock", "id": "audio-model" },
            "audio": {
                "data": encoded,
                "mime": "audio/ogg",
                "name": "voice.ogg"
            }
        })
    );
}

#[tokio::test]
async fn transcribe_audio_rejects_empty_overlong_and_malformed_responses_without_retry() {
    let audio = ogg_opus_fixture();
    let too_long = "a".repeat(20_001);
    let exact = "b".repeat(20_000);
    let (base_url, server) = start_mock(vec![
        MockResponse::json(200, json!({ "data": { "text": "   \n\t" } })),
        MockResponse::json(200, json!({ "data": { "text": too_long } })),
        MockResponse::json(200, json!({ "data": {} })),
        MockResponse::json(200, json!({ "data": { "text": 123 } })),
        MockResponse::json(200, json!({ "data": null })),
        MockResponse::raw(200, "application/json", "not-json"),
        MockResponse::json(200, json!({ "data": { "text": exact } })),
    ])
    .await;
    let client = test_client(base_url);
    let model = transcription_model();

    for _ in 0..6 {
        let error = await_call(client.transcribe_audio(&model, &audio))
            .await
            .expect_err("unusable transcription rejected");
        assert!(
            matches!(error, OpencodeError::InvalidResponse(_)),
            "{error:?}"
        );
        let rendered = format!("{error} {error:?}");
        assert!(!rendered.contains("aaaa"), "{rendered}");
        assert!(!rendered.contains("not-json"), "{rendered}");
        assert_sanitized_error(&error, &[STANDARD.encode(&audio).as_str(), "voice.ogg"]);
    }
    let transcript = await_call(client.transcribe_audio(&model, &audio))
        .await
        .expect("exact 20,000 chars accepted");
    assert_eq!(transcript.chars().count(), 20_000);
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 7, "one request per call, no retries");
    for request in &requests {
        assert_eq!(request.method, "POST");
        assert_eq!(request.target, "/api/experimental/generate/transcription");
        assert_authorized(request);
    }
}

#[tokio::test]
async fn transcribe_audio_scrubs_api_errors_and_does_not_retry_transport_failures() {
    let audio = ogg_opus_fixture();
    let encoded = STANDARD.encode(&audio);
    let model = transcription_model();
    let echoed = format!(
        "bad model mockmock audio-model mockmock/audio-model voice.ogg data:audio/ogg;base64,{encoded} {encoded} {TEST_PASSWORD} http://127.0.0.1:1/"
    );
    let (base_url, server) = start_mock(vec![MockResponse::json(
        400,
        json!({ "_tag": "BadRequestError", "message": echoed }),
    )])
    .await;
    let client = test_client(base_url);
    let error = await_call(client.transcribe_audio(&model, &audio))
        .await
        .expect_err("API error mapped");
    assert!(matches!(error, OpencodeError::Api { status: 400, .. }));
    let rendered = format!("{error} {error:?}");
    assert!(rendered.contains("[REDACTED]"), "{rendered}");
    for secret in [
        encoded.as_str(),
        "voice.ogg",
        "data:audio/ogg",
        "mockmock",
        "audio-model",
        TEST_PASSWORD,
        "http://127.0.0.1",
    ] {
        assert!(!rendered.contains(secret), "leaked {secret}: {rendered}");
    }
    let requests = finish_mock(server).await;
    assert_eq!(requests.len(), 1);

    let (base_url, server) = start_closing_mock().await;
    let client = test_client(base_url);
    let error = await_call(client.transcribe_audio(&model, &audio))
        .await
        .expect_err("closing mock fails");
    assert!(matches!(error, OpencodeError::Transport(_)));
    assert_sanitized_error(&error, &[encoded.as_str(), "voice.ogg"]);
    let second_connections = tokio::time::timeout(CALL_TIMEOUT, server)
        .await
        .expect("closing mock timed out")
        .expect("closing mock task panicked");
    assert_eq!(second_connections, 0, "must not retry automatically");
}

#[tokio::test]
async fn transcribe_audio_rejects_invalid_input_before_network() {
    let (base_url, server) = start_mock(vec![]).await;
    let client = test_client(base_url);
    let valid_audio = ogg_opus_fixture();
    let valid_model = transcription_model();
    let mut bad_variant = transcription_model();
    bad_variant.variant = Some("high".to_owned());
    let cases = [
        (
            ModelRef {
                id: "audio-model".to_owned(),
                provider_id: "bad/provider".to_owned(),
                variant: None,
            },
            valid_audio.clone(),
        ),
        (bad_variant, valid_audio.clone()),
        (valid_model.clone(), Vec::new()),
        (valid_model.clone(), b"GIF89a-not-audio".to_vec()),
        (valid_model.clone(), b"OggS-but-no-opus-header".to_vec()),
        (valid_model.clone(), {
            let mut beyond = b"OggS".to_vec();
            beyond.resize(58, b'x');
            beyond.extend_from_slice(b"OpusHead");
            beyond
        }),
        (
            valid_model.clone(),
            vec![0u8; usize::try_from(MAX_TRANSCRIPTION_AUDIO_BYTES).unwrap() + 1],
        ),
    ];
    for (model, audio) in cases {
        let error = await_call(client.transcribe_audio(&model, &audio))
            .await
            .expect_err("invalid transcription input rejected");
        assert!(
            matches!(error, OpencodeError::InvalidRequest(_)),
            "{error:?}"
        );
    }
    assert!(finish_mock(server).await.is_empty());
}
