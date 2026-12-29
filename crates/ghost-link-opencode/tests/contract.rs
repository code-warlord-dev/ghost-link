use std::fs;
use std::path::PathBuf;

use ghost_link_opencode::{
    CreateSessionRequest, Delivery, FormCancelled, FormField, FormInfo, FormOption, FormReplied,
    InterruptResult, PINNED_OPENCODE_VERSION, PermissionDecision, PermissionReplied,
    PermissionRequest, PromptInboxItem, SavedPermission, ServerEvent, ServerInfo, Session,
    SseParser, decode_form_cancelled, decode_form_created, decode_form_replied,
    decode_permission_asked, decode_permission_replied,
};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/spikes/2026-12-29-opencode-v2.7.0-api/fixtures")
}

fn fixture_text(name: &str) -> String {
    let path = fixtures_dir().join(name);
    fs::read_to_string(&path).unwrap_or_else(|error| panic!("read {}: {error}", path.display()))
}

fn fixture_json(name: &str) -> Value {
    serde_json::from_str(&fixture_text(name))
        .unwrap_or_else(|error| panic!("parse fixture {name}: {error}"))
}

fn parse_fixture<T: DeserializeOwned>(name: &str) -> T {
    let value = fixture_json(name);
    serde_json::from_value(value).unwrap_or_else(|error| panic!("decode fixture {name}: {error}"))
}

#[test]
fn server_info_fixture_parses_and_matches_pinned_version() {
    let info: ServerInfo = parse_fixture("server-info.json");
    assert_eq!(info.version, PINNED_OPENCODE_VERSION);
    assert_eq!(info.pid, Some(12_345));
    assert_eq!(info.hostname.as_deref(), Some("test-host"));
    assert_eq!(info.urls, vec!["http://127.0.0.1:14096"]);
    assert_eq!(
        info.paths
            .as_ref()
            .and_then(|paths| paths.get("tmp"))
            .and_then(Value::as_str),
        Some("/home/test/tmpdir")
    );
    assert_eq!(
        info.capabilities.get("persistentPty"),
        Some(&Value::Bool(true))
    );
}

#[test]
fn session_create_request_fixture_round_trips_wire_shape() {
    let fixture = fixture_json("session-create-request.json");
    let request: CreateSessionRequest = parse_fixture("session-create-request.json");
    assert_eq!(request.id.as_deref(), Some("ses_test_1"));
    assert_eq!(
        request.location.directory,
        PathBuf::from("/home/test/project")
    );
    assert_eq!(request.title.as_deref(), Some("Spike session 1"));
    assert_eq!(
        serde_json::to_value(&request).expect("serialize request"),
        fixture
    );
}

#[test]
fn session_create_response_fixture_parses_session() {
    let fixture = fixture_json("session-create-response.json");
    let session: Session =
        serde_json::from_value(fixture["data"].clone()).expect("decode Session.Info");
    assert_eq!(session.id, "ses_test_1");
    assert_eq!(session.project_id.as_deref(), Some("proj_test_1"));
    assert_eq!(session.title.as_deref(), Some("Spike session 1"));
    assert_eq!(
        session
            .location
            .as_ref()
            .map(|location| location.directory.as_path()),
        Some(std::path::Path::new("/home/test/project"))
    );
    let time = session.time.expect("session time");
    assert_eq!(time.created, Some(1_798_542_339_680));
    assert_eq!(time.updated, Some(1_798_542_339_680));
}

#[test]
fn prompt_queue_response_fixture_parses_inbox_item() {
    let fixture = fixture_json("prompt-queue-response.json");
    let item: PromptInboxItem =
        serde_json::from_value(fixture["data"].clone()).expect("decode inbox item");
    assert_eq!(item.id, "msg_test_1");
    assert_eq!(item.session_id, "ses_test_1");
    assert_eq!(
        item.time.and_then(|time| time.created),
        Some(1_798_542_350_735)
    );
    assert_eq!(item.kind, "user");
    assert_eq!(item.payload, json!({ "text": "Hello spike" }));
    assert_eq!(item.delivery, Some(Delivery::Queue));
}

#[test]
fn saved_permissions_fixture_parses_list() {
    let fixture = fixture_json("permission-saved-list.json");
    let saved: Vec<SavedPermission> =
        serde_json::from_value(fixture["data"].clone()).expect("decode saved permissions");
    assert_eq!(saved.len(), 1);
    let rule = &saved[0];
    assert_eq!(rule.id, "psv_test_001");
    assert_eq!(rule.project_id.as_deref(), Some("proj_test_1"));
    assert_eq!(rule.action, "shell");
    assert_eq!(rule.resource, "printf *");
    let time = rule.time.expect("saved rule time");
    assert_eq!(time.created, Some(1_798_542_622_304));
    assert_eq!(time.updated, Some(1_798_542_622_304));
}

#[test]
fn permission_asked_fixtures_decode_typed_requests() {
    let shell: ServerEvent = parse_fixture("permission-asked-shell.json");
    assert_eq!(shell.kind, "permission.asked");
    let shell_request = shell
        .permission_request()
        .expect("shell permission request");
    assert_eq!(shell_request, decode_permission_asked(&shell).unwrap());
    assert_eq!(shell_request.id, "per_test_001");
    assert_eq!(shell_request.session_id, "ses_perm_1");
    assert_eq!(shell_request.action, "shell");
    assert_eq!(
        shell_request.resources,
        vec!["printf 'spike-permission-ok\\n'"]
    );
    assert_eq!(shell_request.save, vec!["printf *"]);
    assert!(shell_request.metadata.is_none());
    let source = shell_request.source.expect("source");
    assert_eq!(source["type"], "tool");
    assert_eq!(source["messageID"], "msg_gen_012");
    assert_eq!(source["id"], "call_test_005");

    let code_mode: ServerEvent = parse_fixture("permission-asked-opencode-api.json");
    let code_mode_request = decode_permission_asked(&code_mode).expect("opencode_api permission");
    assert_eq!(code_mode_request.id, "per_test_006");
    assert_eq!(code_mode_request.action, "opencode_api");
    assert_eq!(code_mode_request.resources, vec!["GET /api/info"]);
    assert_eq!(code_mode_request.save, vec!["GET /api/info"]);
    assert_eq!(
        code_mode_request.metadata.expect("metadata")["input"],
        json!({ "method": "GET", "url": "opencode:///api/info" })
    );

    let external: ServerEvent = parse_fixture("permission-asked-external-directory.json");
    let external_request =
        decode_permission_asked(&external).expect("external_directory permission");
    assert_eq!(external_request.id, "per_test_007");
    assert_eq!(external_request.action, "external_directory");
    assert_eq!(external_request.resources, vec!["/home/test/*"]);
    assert_eq!(external_request.save, vec!["/home/test/*"]);
}

#[test]
fn permission_shell_list_fixture_parses_requests() {
    let fixture = fixture_json("permission-shell-list.json");
    let requests: Vec<PermissionRequest> =
        serde_json::from_value(fixture["data"].clone()).expect("decode pending permissions");
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].id, "per_test_001");
    assert_eq!(requests[0].session_id, "ses_perm_1");
    assert_eq!(requests[0].action, "shell");
    assert_eq!(
        requests[0].resources,
        vec!["printf 'spike-permission-ok\\n'"]
    );
    assert_eq!(requests[0].save, vec!["printf *"]);
}

#[test]
fn permission_replied_fixtures_decode_typed_events() {
    let cases = [
        ("permission-replied-once.json", "per_test_001", "once"),
        ("permission-replied-always.json", "per_test_002", "always"),
        ("permission-replied-reject.json", "per_test_003", "reject"),
    ];
    for (name, request_id, reply) in cases {
        let event: ServerEvent = parse_fixture(name);
        assert_eq!(event.kind, "permission.replied");
        let replied: PermissionReplied =
            decode_permission_replied(&event).expect("decode permission.replied");
        assert_eq!(
            replied,
            PermissionReplied {
                session_id: "ses_perm_1".to_owned(),
                request_id: request_id.to_owned(),
                reply: reply.to_owned(),
            }
        );
    }
}

#[test]
fn form_created_fixture_decodes_form_info_and_fields() {
    let event: ServerEvent = parse_fixture("form-created.json");
    assert_eq!(event.kind, "form.created");
    let form: FormInfo = event.form_info().expect("form.created payload");
    assert_eq!(form, decode_form_created(&event).unwrap());
    assert_eq!(form.id, "frm_test_001");
    assert_eq!(form.session_id, "ses_form_1");
    assert_eq!(form.title, "Questions");
    assert_eq!(form.metadata.expect("metadata")["kind"], "question");
    assert!(form.state.is_none());
    assert_eq!(
        form.fields,
        vec![FormField {
            key: "q0".to_owned(),
            title: "Spike choice".to_owned(),
            description: Some("Which spike option should be chosen?".to_owned()),
            kind: "string".to_owned(),
            options: vec![
                FormOption {
                    value: "Alpha".to_owned(),
                    label: "Alpha".to_owned(),
                    description: Some("First option".to_owned()),
                },
                FormOption {
                    value: "Beta".to_owned(),
                    label: "Beta".to_owned(),
                    description: Some("Second option".to_owned()),
                },
            ],
            custom: true,
        }]
    );
}

#[test]
fn form_detail_pending_fixture_parses_form_info_with_state() {
    let fixture = fixture_json("form-detail-pending.json");
    let form: FormInfo =
        serde_json::from_value(fixture["data"].clone()).expect("decode Form.Detail");
    assert_eq!(form.id, "frm_test_001");
    assert_eq!(form.session_id, "ses_form_1");
    assert_eq!(form.title, "Questions");
    assert_eq!(form.fields.len(), 1);
    assert_eq!(form.fields[0].key, "q0");
    let state = form.state.expect("form state");
    assert_eq!(state.status, "pending");
    assert!(state.message.is_none());
}

#[test]
fn form_replied_and_cancelled_fixtures_decode_typed_events() {
    let replied_event: ServerEvent = parse_fixture("form-replied.json");
    assert_eq!(replied_event.kind, "form.replied");
    let replied: FormReplied = decode_form_replied(&replied_event).expect("form.replied");
    assert_eq!(replied.id, "frm_test_001");
    assert_eq!(replied.session_id, "ses_form_1");
    assert_eq!(replied.answer.get("q0"), Some(&json!("Alpha")));

    let cancelled_event: ServerEvent = parse_fixture("form-cancelled.json");
    assert_eq!(cancelled_event.kind, "form.cancelled");
    let cancelled: FormCancelled = decode_form_cancelled(&cancelled_event).expect("form.cancelled");
    assert_eq!(
        cancelled,
        FormCancelled {
            id: "frm_test_002".to_owned(),
            session_id: "ses_form_1".to_owned(),
        }
    );
}

#[test]
fn wrong_event_kind_is_rejected_by_typed_decoders() {
    let shell: ServerEvent = parse_fixture("permission-asked-shell.json");
    let error = decode_form_created(&shell).expect_err("permission event is not a form event");
    assert!(matches!(
        error,
        ghost_link_opencode::OpencodeError::InvalidResponse(_)
    ));
    let error = decode_permission_replied(&shell).expect_err("wrong permission event kind");
    assert!(matches!(
        error,
        ghost_link_opencode::OpencodeError::InvalidResponse(_)
    ));
}

#[test]
fn interrupt_fixtures_parse_responses_and_events() {
    let fixture = fixture_json("interrupt-events.json");
    let running: InterruptResult =
        serde_json::from_value(fixture["running_response"].clone()).expect("running response");
    assert!(running.interrupted);
    let idle: InterruptResult =
        serde_json::from_value(fixture["idle_response"].clone()).expect("idle response");
    assert!(!idle.interrupted);

    let events: Vec<ServerEvent> =
        serde_json::from_value(fixture["events"].clone()).expect("interrupt events");
    let kinds: Vec<&str> = events.iter().map(|event| event.kind.as_str()).collect();
    assert_eq!(
        kinds,
        vec![
            "session.inbox.enqueued",
            "session.execution.started",
            "session.inbox.delivered",
            "session.step.started",
            "session.text.delta",
            "session.text.ended",
            "session.step.streamed",
            "session.step.failed",
            "session.execution.interrupted",
        ]
    );
    let first_durable = events[0].durable.as_ref().expect("durable metadata");
    assert_eq!(first_durable["aggregateID"], "ses_test_2");
    assert_eq!(first_durable["seq"], 20);
    assert!(events[4].durable.is_none());
    assert_eq!(events[8].data["reason"], "user");
}

#[test]
fn sse_raw_fixture_parses_to_jsonl_events_and_sequence() {
    let raw = fs::read(fixtures_dir().join("sse-text-raw.sse")).expect("read raw SSE fixture");
    let mut parser = SseParser::new();
    let mut events = parser.push(&raw).expect("parse raw SSE fixture");
    events.extend(parser.finish().expect("finish raw SSE fixture"));

    let expected: Vec<ServerEvent> = fixture_text("sse-text-events.jsonl")
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("parse JSONL event"))
        .collect();
    assert_eq!(events.len(), 14);
    assert_eq!(events, expected);

    let sequence = fixture_json("sse-text-sequence.json");
    let kinds: Vec<&str> = events.iter().map(|event| event.kind.as_str()).collect();
    let expected_kinds: Vec<&str> = sequence["event_types"]
        .as_array()
        .expect("event_types array")
        .iter()
        .map(|value| value.as_str().expect("event type string"))
        .collect();
    assert_eq!(kinds, expected_kinds);
    assert_eq!(events[0].kind, "server.connected");
    assert!(events[0].created.is_none());
    assert_eq!(
        events[3].metadata.as_ref().expect("metadata")["instructions"]["initial"],
        true
    );
}

#[test]
fn sse_parser_handles_byte_by_byte_fixture_chunks() {
    let raw = fs::read(fixtures_dir().join("sse-text-raw.sse")).expect("read raw SSE fixture");
    let mut parser = SseParser::new();
    let mut events = Vec::new();
    for byte in &raw {
        events.extend(
            parser
                .push(std::slice::from_ref(byte))
                .expect("parse byte chunk"),
        );
    }
    events.extend(parser.finish().expect("finish"));
    assert_eq!(events.len(), 14);
    assert_eq!(events[13].kind, "session.execution.succeeded");
}

#[test]
fn wire_enums_serialize_to_protocol_values() {
    assert_eq!(
        serde_json::to_value(Delivery::Queue).unwrap(),
        json!("queue")
    );
    assert_eq!(
        serde_json::to_value(Delivery::Steer).unwrap(),
        json!("steer")
    );
    assert_eq!(Delivery::Queue.as_str(), "queue");
    assert_eq!(Delivery::Steer.as_str(), "steer");
    assert_eq!(
        serde_json::to_value(PermissionDecision::Once).unwrap(),
        json!("once")
    );
    assert_eq!(
        serde_json::to_value(PermissionDecision::Always).unwrap(),
        json!("always")
    );
    assert_eq!(
        serde_json::to_value(PermissionDecision::Reject).unwrap(),
        json!("reject")
    );
    assert_eq!(PermissionDecision::Once.as_str(), "once");
    assert_eq!(PermissionDecision::Always.as_str(), "always");
    assert_eq!(PermissionDecision::Reject.as_str(), "reject");
}
