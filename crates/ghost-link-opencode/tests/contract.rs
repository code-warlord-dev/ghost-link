use std::fs;
use std::path::PathBuf;

use ghost_link_opencode::{
    CreateSessionRequest, Delivery, FormCancelled, FormField, FormInfo, FormOption, FormReplied,
    InterruptResult, MessageContent, MessageError, ModelInfo, ModelRef, PINNED_OPENCODE_VERSION,
    PermissionDecision, PermissionReplied, PermissionRequest, PromptInboxItem, SavedPermission,
    ServerEvent, ServerInfo, Session, SessionInfo, SessionMessage, SseParser, ToolEventStatus,
    assistant_text, decode_form_cancelled, decode_form_created, decode_form_replied,
    decode_permission_asked, decode_permission_replied, decode_session_text_delta,
    decode_session_text_ended, decode_session_text_started, decode_session_tool_event,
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
    assert_eq!(session.model, None);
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
fn model_ref_and_session_model_round_trip_wire_shape() {
    let reference = json!({ "id": "mock-model", "providerID": "mockmock" });
    let decoded: ModelRef = serde_json::from_value(reference.clone()).expect("decode Model.Ref");
    assert_eq!(decoded.id, "mock-model");
    assert_eq!(decoded.provider_id, "mockmock");
    assert_eq!(decoded.variant, None);
    assert_eq!(
        serde_json::to_value(&decoded).expect("serialize Model.Ref"),
        reference
    );

    let with_variant = json!({
        "id": "claude-sonnet",
        "providerID": "anthropic",
        "variant": "high"
    });
    let decoded: ModelRef =
        serde_json::from_value(with_variant.clone()).expect("decode variant Model.Ref");
    assert_eq!(decoded.variant.as_deref(), Some("high"));
    assert_eq!(
        serde_json::to_value(&decoded).expect("serialize variant Model.Ref"),
        with_variant
    );

    let session: Session = serde_json::from_value(json!({
        "id": "ses_model",
        "title": "Model session",
        "model": { "id": "mock-model", "providerID": "mockmock", "variant": "high" },
        "location": { "directory": "/home/test/project" }
    }))
    .expect("decode session with model");
    assert_eq!(
        session.model,
        Some(ModelRef {
            id: "mock-model".to_owned(),
            provider_id: "mockmock".to_owned(),
            variant: Some("high".to_owned()),
        })
    );
}

#[test]
fn model_info_parses_full_and_minimal_catalog_entries() {
    let full: ModelInfo = serde_json::from_value(json!({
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
    }))
    .expect("decode full Model.Info");
    assert_eq!(full.id, "mockmock/mock-model");
    assert_eq!(full.model_id, "mock-model");
    assert_eq!(full.provider_id, "mockmock");
    assert_eq!(full.name.as_deref(), Some("Mock Model"));
    assert_eq!(full.enabled, Some(true));
    assert_eq!(full.status.as_deref(), Some("active"));
    assert_eq!(full.variants, vec!["low", "medium", "high"]);

    let minimal: ModelInfo = serde_json::from_value(json!({
        "id": "minimal/minimal",
        "modelID": "minimal",
        "providerID": "minimal"
    }))
    .expect("decode minimal Model.Info");
    assert_eq!(minimal.name, None);
    assert_eq!(minimal.enabled, None);
    assert_eq!(minimal.status, None);
    assert!(minimal.variants.is_empty());

    let disabled: ModelInfo = serde_json::from_value(json!({
        "id": "other/disabled",
        "modelID": "disabled",
        "providerID": "other",
        "name": "Disabled",
        "status": "deprecated",
        "enabled": false,
        "variants": []
    }))
    .expect("decode disabled Model.Info");
    assert_eq!(disabled.enabled, Some(false));
    assert_eq!(disabled.status.as_deref(), Some("deprecated"));
    assert!(disabled.variants.is_empty());

    assert!(
        serde_json::from_value::<ModelInfo>(json!({
            "id": "missing-model-id",
            "providerID": "mockmock"
        }))
        .is_err()
    );
    assert!(
        serde_json::from_value::<ModelInfo>(json!({
            "id": "mockmock/mock-model",
            "modelID": "mock-model",
            "providerID": "mockmock",
            "enabled": "yes"
        }))
        .is_err()
    );
}

#[test]
fn model_info_variants_parse_tolerantly_validates_dedupes_and_bounds() {
    let model: ModelInfo = serde_json::from_value(json!({
        "id": "mockmock/mock-model",
        "modelID": "mock-model",
        "providerID": "mockmock",
        "variants": [
            { "id": "low", "settings": { "reasoningEffort": "low" } },
            { "id": "high", "unknownFuture": [1, 2, 3] },
            { "id": "low" },
            { "id": "max", "settings": { "nested": true } },
            { "id": "" },
            { "id": "bad id" },
            { "id": "bad/id" },
            { "id": "bad\nid" },
            { "id": "v".repeat(65) },
            { "id": 7 },
            { "settings": {} },
            { "not": "a variant" },
            "plain-string",
            null,
            42,
            [],
            { "id": "high-2_1.0" }
        ]
    }))
    .expect("decode tolerant Model.Info variants");
    assert_eq!(model.variants, vec!["low", "high", "max", "high-2_1.0"]);

    let overlong_id = "v".repeat(65);
    for malformed in [
        json!(null),
        json!("not-an-array"),
        json!({ "id": "low" }),
        json!([null, 1, "low", [], {}, { "id": 3 }]),
        json!([{ "id": overlong_id.as_str() }]),
    ] {
        let model: ModelInfo = serde_json::from_value(json!({
            "id": "mockmock/mock-model",
            "modelID": "mock-model",
            "providerID": "mockmock",
            "variants": malformed.clone()
        }))
        .expect("malformed variants metadata must not fail model decoding");
        assert!(model.variants.is_empty(), "{malformed}");
    }

    let many: Vec<Value> = (0..70)
        .map(|index| json!({ "id": format!("variant-{index:02}") }))
        .collect();
    let model: ModelInfo = serde_json::from_value(json!({
        "id": "mockmock/mock-model",
        "modelID": "mock-model",
        "providerID": "mockmock",
        "variants": many
    }))
    .expect("decode bounded variants");
    assert_eq!(
        model.variants.len(),
        ghost_link_opencode::MAX_MODEL_VARIANTS
    );
    assert_eq!(model.variants[0], "variant-00");
    assert_eq!(model.variants[63], "variant-63");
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
fn form_list_items_tolerate_unknown_fields_and_optional_state() {
    let mut without_state = fixture_json("form-created.json")["data"]["form"].clone();
    without_state["unknown"] = json!({ "future": true });
    without_state["fields"][0]["unknownField"] = json!("ignored");
    without_state["fields"][0]["options"][0]["unknownOption"] = json!(123);
    let mut with_state = fixture_json("form-detail-pending.json")["data"].clone();
    with_state["unknown"] = json!([]);
    let forms: Vec<FormInfo> =
        serde_json::from_value(json!([without_state, with_state])).expect("decode form list");
    assert_eq!(forms.len(), 2);
    assert_eq!(forms[0].id, "frm_test_001");
    assert_eq!(forms[0].session_id, "ses_form_1");
    assert!(forms[0].state.is_none());
    assert_eq!(forms[0].fields[0].options.len(), 2);
    assert_eq!(
        forms[1].state.as_ref().map(|state| state.status.as_str()),
        Some("pending")
    );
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
fn messages_text_fixture_parses_typed_messages_and_extracts_text() {
    let fixture = fixture_json("messages-text.json");
    let messages: Vec<SessionMessage> =
        serde_json::from_value(fixture["data"].clone()).expect("decode messages-text.json");
    assert_eq!(messages.len(), 3);
    assert_eq!(messages[0].id, "msg_gen_002");
    assert_eq!(messages[0].kind, "idle");
    assert_eq!(
        messages[0].time.and_then(|time| time.created),
        Some(1_798_542_350_868)
    );
    assert_eq!(messages[0].outcome.as_deref(), Some("succeeded"));
    assert!(messages[0].content.is_empty());
    assert_eq!(messages[0].text(), None);
    assert_eq!(messages[0].assistant_text(), None);

    let assistant = &messages[1];
    assert_eq!(assistant.id, "msg_gen_001");
    assert_eq!(assistant.kind, "assistant");
    let time = assistant.time.expect("assistant time");
    assert_eq!(time.created, Some(1_798_542_350_817));
    assert_eq!(time.first_token, Some(1_798_542_350_845));
    assert_eq!(time.streamed, Some(1_798_542_350_851));
    assert_eq!(time.completed, Some(1_798_542_350_862));
    assert_eq!(assistant.finish.as_deref(), Some("stop"));
    assert_eq!(assistant.error, None);
    assert_eq!(assistant.outcome, None);
    assert_eq!(
        assistant.content,
        vec![MessageContent {
            kind: "text".to_owned(),
            text: Some("MOCK_TEXT: hello from mock".to_owned()),
            id: None,
            name: None,
            executed: None,
            state: None,
        }]
    );
    assert_eq!(
        assistant.assistant_text().as_deref(),
        Some("MOCK_TEXT: hello from mock")
    );
    assert_eq!(
        assistant.text().as_deref(),
        Some("MOCK_TEXT: hello from mock")
    );

    let user = &messages[2];
    assert_eq!(user.id, "msg_test_1");
    assert_eq!(user.kind, "user");
    assert_eq!(user.text.as_deref(), Some("Hello spike"));
    assert_eq!(
        user.time.and_then(|time| time.created),
        Some(1_798_542_350_798)
    );
    assert_eq!(user.text().as_deref(), Some("Hello spike"));
    assert_eq!(user.assistant_text(), None);
    assert!(user.content.is_empty());
    assert_eq!(user.finish, None);
    assert_eq!(user.error, None);
    assert_eq!(user.outcome, None);

    assert_eq!(
        assistant_text(&messages).as_deref(),
        Some("MOCK_TEXT: hello from mock")
    );
}

#[test]
fn tool_only_and_empty_assistant_messages_are_skipped_for_final_text() {
    let permission_fixture = fixture_json("messages-permission-once.json");
    let permission_messages: Vec<SessionMessage> =
        serde_json::from_value(permission_fixture["data"].clone())
            .expect("decode messages-permission-once.json");
    assert_eq!(permission_messages.len(), 4);
    let tool_assistant = &permission_messages[2];
    assert_eq!(tool_assistant.id, "msg_gen_012");
    assert_eq!(tool_assistant.finish.as_deref(), Some("tool-calls"));
    assert_eq!(tool_assistant.assistant_text(), None);
    assert_eq!(tool_assistant.text(), None);
    let tool = &tool_assistant.content[0];
    assert_eq!(tool.kind, "tool");
    assert_eq!(tool.id.as_deref(), Some("call_test_005"));
    assert_eq!(tool.name.as_deref(), Some("shell"));
    assert_eq!(tool.executed, Some(false));
    let state = tool.state.as_ref().expect("tool state");
    assert_eq!(state["status"], "completed");
    assert_eq!(state["input"]["description"], "spike harmless command");
    assert_eq!(
        assistant_text(&permission_messages).as_deref(),
        Some("MOCK_TOOL_DONE results=1 last=spike-permission-ok\n")
    );

    let form_fixture = fixture_json("messages-form-reply.json");
    let form_messages: Vec<SessionMessage> = serde_json::from_value(form_fixture["data"].clone())
        .expect("decode messages-form-reply.json");
    assert_eq!(form_messages.len(), 4);
    let question_tool = &form_messages[2].content[0];
    assert_eq!(question_tool.kind, "tool");
    assert_eq!(question_tool.name.as_deref(), Some("question"));
    assert_eq!(
        assistant_text(&form_messages).as_deref(),
        Some(
            "MOCK_QUESTION_DONE last=User has answered your questions: \"Which spike option should be chosen?\"=\"Alpha\". You can now continue with the user's answers in mind."
        )
    );

    let restart = fixture_json("restart-reconcile.json");
    assert_eq!(
        restart["after_restart"]["session_active"],
        json!({"data": {}})
    );
    assert_eq!(restart["after_restart"]["inbox"], json!({"data": []}));
    let restart_messages: Vec<SessionMessage> =
        serde_json::from_value(restart["after_restart"]["messages"].clone())
            .expect("decode restart messages");
    assert_eq!(restart_messages.len(), 2);
    let partial = &restart_messages[0];
    assert_eq!(partial.id, "msg_gen_restart_partial");
    assert_eq!(partial.kind, "assistant");
    assert_eq!(partial.finish, None);
    assert!(partial.error.is_none());
    let partial_time = partial.time.expect("partial time");
    assert_eq!(partial_time.created, Some(1_798_542_558_121));
    assert_eq!(partial_time.first_token, Some(1_798_542_558_137));
    assert_eq!(partial_time.completed, None);
    assert_eq!(partial.content[0].kind, "text");
    assert_eq!(partial.content[0].text.as_deref(), Some(""));
    assert_eq!(partial.assistant_text(), None);
    assert_eq!(partial.text(), None);
    assert_eq!(restart_messages[1].id, "msg_restart_slow");
    assert_eq!(restart_messages[1].kind, "user");
    assert_eq!(
        restart_messages[1].text.as_deref(),
        Some("Run before crash")
    );
    assert_eq!(assistant_text(&restart_messages), None);
}

#[test]
fn assistant_text_concatenates_parts_and_prefers_newest_reply() {
    let message: SessionMessage = serde_json::from_value(json!({
        "id": "msg_parts",
        "type": "assistant",
        "time": {"created": 10},
        "content": [
            {"type": "text", "text": "Hel"},
            {"type": "reasoning", "text": "hidden reasoning"},
            {"type": "text", "text": "lo"},
            {
                "type": "tool",
                "id": "call_1",
                "name": "shell",
                "state": {"status": "completed", "input": {"command": "true"}}
            }
        ],
        "finish": "stop",
        "futureField": {"ignored": true}
    }))
    .expect("decode synthetic assistant message");
    assert_eq!(message.assistant_text().as_deref(), Some("Hello"));
    assert_eq!(message.text().as_deref(), Some("Hello"));

    let errored: SessionMessage = serde_json::from_value(json!({
        "id": "msg_error",
        "type": "assistant",
        "time": {"created": 20, "completed": 21},
        "content": [{"type": "text", "text": "partial"}],
        "finish": "error",
        "error": {"type": "aborted", "message": "Step interrupted"}
    }))
    .expect("decode errored assistant message");
    assert_eq!(
        errored.error,
        Some(MessageError {
            kind: "aborted".to_owned(),
            message: Some("Step interrupted".to_owned()),
            status: None,
            retry_after_ms: None,
        })
    );
    assert_eq!(errored.assistant_text().as_deref(), Some("partial"));

    let empty_partial: SessionMessage = serde_json::from_value(json!({
        "id": "msg_partial",
        "type": "assistant",
        "time": {"created": 30},
        "content": [{"type": "text", "text": ""}]
    }))
    .expect("decode partial assistant message");
    let newest_tool_only: SessionMessage = serde_json::from_value(json!({
        "id": "msg_tool",
        "type": "assistant",
        "time": {"created": 40},
        "content": [{"type": "tool", "id": "call_2", "name": "shell", "state": {"status": "running"}}]
    }))
    .expect("decode tool-only message");
    let newest_text: SessionMessage = serde_json::from_value(json!({
        "id": "msg_final",
        "type": "assistant",
        "time": {"created": 50},
        "content": [{"type": "text", "text": "final answer"}],
        "finish": "stop"
    }))
    .expect("decode final message");
    let older_text = message;
    let messages = vec![empty_partial, newest_tool_only, newest_text, older_text];
    assert_eq!(assistant_text(&messages).as_deref(), Some("final answer"));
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

#[test]
fn session_list_response_fixture_parses_session_info_entries() {
    let fixture = fixture_json("session-list-response.json");
    let sessions: Vec<SessionInfo> =
        serde_json::from_value(fixture["data"].clone()).expect("decode Session.Info list");
    assert_eq!(sessions.len(), 2);
    assert_eq!(sessions[0].id, "ses_test_2");
    assert_eq!(sessions[0].project_id.as_deref(), Some("proj_test_1"));
    assert_eq!(sessions[0].title.as_deref(), Some("Spike session 2"));
    assert_eq!(
        sessions[0]
            .location
            .as_ref()
            .map(|location| location.directory.as_path()),
        Some(std::path::Path::new("/home/test/project"))
    );
    assert_eq!(
        sessions[0].time.expect("time").updated,
        Some(1_798_542_394_790)
    );
    assert_eq!(sessions[1].id, "ses_test_1");
    assert_eq!(
        sessions[1].time.expect("time").updated,
        Some(1_798_542_339_680)
    );
}

#[test]
fn streaming_text_fixture_events_decode_typed_fields_and_redact_debug() {
    let text = fixture_text("sse-text-events.jsonl");
    let events: Vec<ServerEvent> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).expect("decode JSONL event"))
        .collect();

    let started_event = events
        .iter()
        .find(|event| event.kind == "session.text.started")
        .expect("session.text.started fixture");
    let started = decode_session_text_started(started_event).expect("decode text started");
    assert_eq!(started.session_id, "ses_test_1");
    assert_eq!(started.assistant_message_id.as_deref(), Some("msg_gen_001"));
    assert_eq!(started.ordinal, 0);

    let delta_event = events
        .iter()
        .find(|event| event.kind == "session.text.delta")
        .expect("session.text.delta fixture");
    let delta = decode_session_text_delta(delta_event).expect("decode text delta");
    assert_eq!(delta.session_id, "ses_test_1");
    assert_eq!(delta.assistant_message_id.as_deref(), Some("msg_gen_001"));
    assert_eq!(delta.ordinal, 0);
    assert_eq!(delta.delta, "MOCK_TEXT: hello from mock");
    let debug = format!("{delta:?}");
    assert!(!debug.contains("MOCK_TEXT"), "{debug}");
    assert!(debug.contains("redacted"), "{debug}");

    let ended_event = events
        .iter()
        .find(|event| event.kind == "session.text.ended")
        .expect("session.text.ended fixture");
    let ended = decode_session_text_ended(ended_event).expect("decode text ended");
    assert_eq!(ended.session_id, "ses_test_1");
    assert_eq!(ended.ordinal, 0);
    assert_eq!(ended.text, "MOCK_TEXT: hello from mock");
    let debug = format!("{ended:?}");
    assert!(!debug.contains("MOCK_TEXT"), "{debug}");
    assert!(debug.contains("redacted"), "{debug}");

    let malformed_delta: ServerEvent = serde_json::from_value(json!({
        "type": "session.text.delta",
        "data": { "sessionID": "ses_test_1", "delta": 123, "secret": "do not echo" }
    }))
    .unwrap();
    let error = decode_session_text_delta(&malformed_delta).expect_err("non-string delta");
    let rendered = format!("{error} {error:?}");
    assert!(!rendered.contains("do not echo"), "{rendered}");

    let missing_session: ServerEvent = serde_json::from_value(json!({
        "type": "session.text.ended",
        "data": { "text": "secret text" }
    }))
    .unwrap();
    let error = decode_session_text_ended(&missing_session).expect_err("missing session id");
    let rendered = format!("{error} {error:?}");
    assert!(!rendered.contains("secret text"), "{rendered}");

    let wrong_kind = decode_session_text_started(delta_event).expect_err("wrong kind");
    assert!(matches!(
        wrong_kind,
        ghost_link_opencode::OpencodeError::InvalidResponse(_)
    ));
}

#[test]
fn streaming_tool_fixture_events_decode_status_without_error_or_input_payload() {
    let fixture = fixture_json("permission-two-pending-reject-sequence.json");
    let events: Vec<ServerEvent> = serde_json::from_value(fixture).expect("decode events");
    let failures: Vec<_> = events
        .iter()
        .filter(|event| event.kind == "session.tool.failed")
        .map(|event| decode_session_tool_event(event).expect("decode tool.failed"))
        .collect();
    assert_eq!(failures.len(), 2);
    assert_eq!(failures[0].session_id, "ses_perm_2");
    assert_eq!(
        failures[0].assistant_message_id.as_deref(),
        Some("msg_gen_020")
    );
    assert_eq!(failures[0].tool_call_id.as_deref(), Some("call_test_005"));
    assert_eq!(failures[0].status, ToolEventStatus::Failed);
    assert_eq!(failures[0].name, None);
    assert_eq!(failures[1].tool_call_id.as_deref(), Some("call_test_006"));
    let debug = format!("{:?}", failures[0]);
    assert!(!debug.contains("declined"), "{debug}");
    assert!(!debug.contains("printf"), "{debug}");
    assert_eq!(ToolEventStatus::Failed.as_str(), "failed");

    let called: ServerEvent = serde_json::from_value(json!({
        "type": "session.tool.called",
        "data": {
            "sessionID": "ses_perm_2",
            "assistantMessageID": "msg_gen_020",
            "id": "call_test_005",
            "name": "shell",
            "input": { "command": "printf secret-command" },
            "error": { "message": "secret error" }
        }
    }))
    .unwrap();
    let decoded = decode_session_tool_event(&called).expect("decode tool.called");
    assert_eq!(decoded.status, ToolEventStatus::Called);
    assert_eq!(decoded.tool_call_id.as_deref(), Some("call_test_005"));
    assert_eq!(decoded.name.as_deref(), Some("shell"));
    let debug = format!("{decoded:?}");
    assert!(!debug.contains("secret-command"), "{debug}");
    assert!(!debug.contains("secret error"), "{debug}");
    assert!(!debug.contains("shell"), "{debug}");

    let tool_string: ServerEvent = serde_json::from_value(json!({
        "type": "session.tool.progress",
        "data": { "sessionID": "ses_perm_2", "id": "call_1", "tool": "read" }
    }))
    .unwrap();
    let decoded = decode_session_tool_event(&tool_string).expect("decode tool string name");
    assert_eq!(decoded.status, ToolEventStatus::Progress);
    assert_eq!(decoded.name.as_deref(), Some("read"));
    assert_eq!(decoded.status.as_str(), "running");

    let tool_object: ServerEvent = serde_json::from_value(json!({
        "type": "session.tool.called",
        "data": { "sessionID": "ses_perm_2", "id": "call_2", "tool": { "name": "grep" } }
    }))
    .unwrap();
    let decoded = decode_session_tool_event(&tool_object).expect("decode tool object name");
    assert_eq!(decoded.name.as_deref(), Some("grep"));

    for (kind, expected) in [
        ("session.tool.input.started", ToolEventStatus::InputStarted),
        ("session.tool.input.ended", ToolEventStatus::InputEnded),
        ("session.tool.called", ToolEventStatus::Called),
        ("session.tool.progress", ToolEventStatus::Progress),
        ("session.tool.success", ToolEventStatus::Success),
        ("session.tool.failed", ToolEventStatus::Failed),
    ] {
        let event: ServerEvent = serde_json::from_value(json!({
            "type": kind,
            "data": { "sessionID": "ses_tool", "id": "call_x", "name": "shell" }
        }))
        .unwrap();
        assert_eq!(decode_session_tool_event(&event).unwrap().status, expected);
    }
    assert_eq!(ToolEventStatus::Success.as_str(), "completed");

    let malformed: ServerEvent = serde_json::from_value(json!({
        "type": "session.tool.failed",
        "data": { "id": "call_x", "error": { "message": "leak this command" } }
    }))
    .unwrap();
    let error = decode_session_tool_event(&malformed).expect_err("missing session id");
    let rendered = format!("{error} {error:?}");
    assert!(!rendered.contains("leak this command"), "{rendered}");

    let unsupported: ServerEvent = serde_json::from_value(json!({
        "type": "session.tool.unknown",
        "data": { "sessionID": "ses_tool" }
    }))
    .unwrap();
    assert!(decode_session_tool_event(&unsupported).is_err());
}

#[test]
fn user_message_files_parse_tolerantly_and_debug_redacts_content_and_payloads() {
    let secret_text = "secret user mirror text";
    let sample_file_data = "aGVsbG8=";
    let secret_name = "private-screenshot.png";
    let message: SessionMessage = serde_json::from_value(json!({
        "id": "msg_files_1",
        "type": "user",
        "time": { "created": 1234 },
        "text": secret_text,
        "futureField": { "nested": true },
        "files": [
            {
                "data": sample_file_data,
                "mime": "image/png",
                "name": secret_name,
                "source": { "type": "inline" },
                "unknownFileField": "ignored"
            },
            { "mime": "image/jpeg" },
            "malformed-entry"
        ]
    }))
    .expect("parse user message with files");
    assert_eq!(message.kind, "user");
    assert_eq!(message.files.len(), 3);
    assert_eq!(message.files[0].data, sample_file_data);
    assert_eq!(message.files[0].mime.as_deref(), Some("image/png"));
    assert_eq!(message.files[0].name.as_deref(), Some(secret_name));
    assert_eq!(
        message.files[0].source.as_ref().unwrap()["type"],
        json!("inline")
    );
    assert!(message.files[1].data.is_empty());
    assert_eq!(message.files[1].mime.as_deref(), Some("image/jpeg"));

    let message_debug = format!("{message:?}");
    for secret in [
        secret_text,
        sample_file_data,
        secret_name,
        "private-screenshot",
    ] {
        assert!(
            !message_debug.contains(secret),
            "Debug leaked {secret}: {message_debug}"
        );
    }
    assert!(message_debug.contains("[REDACTED]"), "{message_debug}");

    let file_debug = format!("{:?}", message.files[0]);
    for secret in [sample_file_data, secret_name, "private-screenshot"] {
        assert!(!file_debug.contains(secret), "{file_debug}");
    }
    assert!(file_debug.contains("[REDACTED]"), "{file_debug}");

    let assistant: SessionMessage = serde_json::from_value(json!({
        "id": "msg_assistant_secret",
        "type": "assistant",
        "content": [{
            "type": "text",
            "text": "secret assistant reply",
            "id": "secret-tool-id",
            "name": "secret-tool-name",
            "state": { "output": "secret tool output" }
        }],
        "error": { "type": "failed", "message": "secret error text" }
    }))
    .unwrap();
    let assistant_debug = format!("{assistant:?}");
    for secret in [
        "secret assistant reply",
        "secret-tool-id",
        "secret-tool-name",
        "secret tool output",
        "secret error text",
    ] {
        assert!(
            !assistant_debug.contains(secret),
            "Debug leaked {secret}: {assistant_debug}"
        );
    }
    assert!(assistant_debug.contains("[REDACTED]"), "{assistant_debug}");
}

#[test]
fn session_archived_markers_are_parsed_tolerantly() {
    let plain: Session = serde_json::from_value(json!({
        "id": "ses_plain",
        "location": { "directory": "/tmp/project" }
    }))
    .unwrap();
    assert!(!plain.is_archived());
    assert_eq!(plain.archived, None);

    let top_level: Session = serde_json::from_value(json!({
        "id": "ses_archived_flag",
        "archived": true
    }))
    .unwrap();
    assert!(top_level.is_archived());

    let time_marker: Session = serde_json::from_value(json!({
        "id": "ses_archived_time",
        "time": { "created": 10, "archived": 5000 }
    }))
    .unwrap();
    assert_eq!(time_marker.time.unwrap().archived, Some(5000));
    assert!(time_marker.is_archived());

    let false_flag: Session = serde_json::from_value(json!({
        "id": "ses_active",
        "archived": false,
        "time": { "archived": false }
    }))
    .unwrap();
    assert!(!false_flag.is_archived());

    let malformed: Session = serde_json::from_value(json!({
        "id": "ses_malformed_archive",
        "archived": { "unexpected": true },
        "time": { "archived": "not-a-number" },
        "unknown": "ignored"
    }))
    .unwrap();
    assert!(!malformed.is_archived());
}
