use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ghost_link_opencode::{SessionMessage, Url};
use ghost_link_store::{BridgeCursor, ChatMode, Store};
use serde_json::{Value, json};

use crate::config::{
    BridgeConfig, DEFAULT_INSTANCE_LABEL, DEFAULT_MAX_CONCURRENT_MIRRORS, DEFAULT_MIRROR_POLL_MS,
    MAX_MAX_CONCURRENT_MIRRORS, MAX_MIRROR_POLL_MS, MIN_MAX_CONCURRENT_MIRRORS, MIN_MIRROR_POLL_MS,
};
use crate::dialogue::lock_store;
use crate::format::utf16_len;
use crate::lifecycle::shutdown_channel;
use crate::mirror::{
    ImageSkipReason, MAX_MIRROR_TRACKED_CHATS, MIRROR_MAX_CAPTION_UTF16_UNITS,
    MIRROR_MAX_IMAGE_BASE64_BYTES, MIRROR_MAX_MESSAGE_PAGES, MIRROR_MAX_ORIGIN_LOOKUP_PAGES,
    MIRROR_MAX_TEXT_UTF16_UNITS, MIRROR_MESSAGE_PAGE_LIMIT, MIRROR_PAUSED_NOTICE, MirrorControl,
    MirrorImage, MirrorWorker, assistant_signature_html, bootstrap_cursor,
    build_assistant_text_chunks, build_text_chunks, mirror_backoff, select_pending_mirror_messages,
    signature_html, sorted_mirror_messages, telegram_origin_skip_reason, validate_mirror_images,
};
use crate::test_support::{
    LogCapture, MockOpencode, MockRequest, MockTelegram, TEST_OPENCODE_PASSWORD,
    TEST_TELEGRAM_TOKEN, wait_for,
};

const OWNER_ID: u64 = 383_333_111;
const CHAT_ID: i64 = 383_333_111;
const CHAT_B: i64 = 383_333_333;
const PROJECT_NAME: &str = "ghostlink";
const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";
const SESSION_A: &str = "ses_mirror_a";
const SESSION_B: &str = "ses_mirror_b";
const SESSION_C: &str = "ses_mirror_c";
const SIGNATURE: &str = "<i>└─ Отправлено с GhostLink.OpenCode.TUI</i>";
const ASSISTANT_SIGNATURE: &str = "<i>└─ Ответ из GhostLink.OpenCode.TUI</i>";

const PNG_BYTES: &[u8] = b"\x89PNG\r\n\x1a\nMIRROR-PNG-DATA";
const JPEG_BYTES: &[u8] = b"\xFF\xD8\xFFMIRROR-JPEG-DATA";
const WEBP_BYTES: &[u8] = b"RIFF\x00\x00\x00\x00WEBPMIRROR-DATA";

fn projects() -> BTreeMap<String, PathBuf> {
    BTreeMap::from([(PROJECT_NAME.to_owned(), PathBuf::from(PROJECT_DIR))])
}

fn config() -> BridgeConfig {
    BridgeConfig {
        mirror_poll_ms: DEFAULT_MIRROR_POLL_MS,
        max_concurrent_mirrors: DEFAULT_MAX_CONCURRENT_MIRRORS,
        instance_label: DEFAULT_INSTANCE_LABEL.to_owned(),
    }
}

fn test_timing() -> (Duration, [Duration; 5]) {
    (Duration::from_millis(5), [Duration::from_millis(10); 5])
}

fn worker(
    telegram: &MockTelegram,
    opencode: &MockOpencode,
    store: &Arc<Mutex<Store>>,
    allowed: &[u64],
    config: BridgeConfig,
    control: MirrorControl,
    timing: (Duration, [Duration; 5]),
) -> MirrorWorker {
    MirrorWorker::with_test_timing(
        Arc::new(telegram.client()),
        Arc::new(opencode.client()),
        Arc::clone(store),
        projects(),
        allowed,
        config,
        control,
        timing.0,
        timing.1,
    )
}

struct MirrorRig {
    telegram: MockTelegram,
    opencode: MockOpencode,
    store: Arc<Mutex<Store>>,
    control: MirrorControl,
    worker: MirrorWorker,
}

impl MirrorRig {
    async fn new() -> Self {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let control = MirrorControl::new();
        {
            let store = lock_store(&store);
            store.set_mode(CHAT_ID, ChatMode::Bridge).expect("mode");
            store.set_project(CHAT_ID, PROJECT_NAME).expect("project");
            store.set_session(CHAT_ID, SESSION_A).expect("session");
        }
        opencode.put_session(available_session(SESSION_A));
        let worker = worker(
            &telegram,
            &opencode,
            &store,
            &[OWNER_ID],
            config(),
            control.clone(),
            test_timing(),
        );
        Self {
            telegram,
            opencode,
            store,
            control,
            worker,
        }
    }

    async fn cycle(&self) {
        self.worker.run_cycle_for_test().await;
    }

    fn cursor(&self, session_id: &str) -> Option<BridgeCursor> {
        lock_store(&self.store)
            .get_cursor(CHAT_ID, session_id)
            .expect("get cursor")
    }

    fn status_line(&self, session_id: Option<&str>) -> &'static str {
        self.control
            .state_for(CHAT_ID, ChatMode::Bridge, session_id)
            .status_line()
    }
}

fn available_session(id: &str) -> Value {
    json!({
        "id": id,
        "location": { "directory": PROJECT_DIR }
    })
}

fn user_message(id: &str, created: Option<i64>, text: &str) -> Value {
    let mut message = json!({
        "id": id,
        "type": "user",
        "text": text
    });
    if let Some(created) = created {
        message["time"] = json!({ "created": created });
    }
    message
}

fn user_message_with_files(
    id: &str,
    created: Option<i64>,
    text: Option<&str>,
    files: Value,
) -> Value {
    let mut message = json!({
        "id": id,
        "type": "user",
        "files": files
    });
    if let Some(created) = created {
        message["time"] = json!({ "created": created });
    }
    if let Some(text) = text {
        message["text"] = json!(text);
    }
    message
}

fn assistant_message(id: &str, created: i64, text: &str) -> Value {
    assistant_message_with_finish(id, created, text, Some("stop"))
}

fn assistant_message_with_finish(
    id: &str,
    created: i64,
    text: &str,
    finish: Option<&str>,
) -> Value {
    let mut message = json!({
        "id": id,
        "type": "assistant",
        "time": { "created": created },
        "content": [{ "type": "text", "text": text }]
    });
    if let Some(finish) = finish {
        message["finish"] = json!(finish);
    }
    message
}

fn assistant_parts_message(id: &str, created: i64, parts: Value, finish: Option<&str>) -> Value {
    let mut message = json!({
        "id": id,
        "type": "assistant",
        "time": { "created": created },
        "content": parts
    });
    if let Some(finish) = finish {
        message["finish"] = json!(finish);
    }
    message
}

fn image_file(mime: &str, bytes: &[u8], name: &str) -> Value {
    json!({
        "data": STANDARD.encode(bytes),
        "mime": mime,
        "name": name,
        "source": { "type": "inline" }
    })
}

fn parse_message(value: Value) -> SessionMessage {
    serde_json::from_value(value).expect("parse SessionMessage")
}

fn request_query(request: &MockRequest) -> BTreeMap<String, String> {
    Url::parse(&format!("http://127.0.0.1{}", request.target))
        .expect("parse mock request target")
        .query_pairs()
        .into_owned()
        .collect()
}

fn mock_message_target(session_id: &str, params: &[(&str, &str)]) -> String {
    let mut url = Url::parse("http://127.0.0.1/").expect("parse base url");
    url.set_path(&format!("/api/session/{session_id}/message"));
    url.query_pairs_mut().extend_pairs(params);
    format!(
        "{}?{}",
        url.path(),
        url.query().expect("mock message query string")
    )
}

async fn mock_raw_get(url: &Url, path_and_query: &str) -> (u16, Value) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let host = url.host_str().expect("mock host");
    let port = url.port_or_known_default().expect("mock port");
    let mut stream = tokio::net::TcpStream::connect((host, port))
        .await
        .expect("connect mock opencode");
    let auth = STANDARD.encode(format!("opencode:{TEST_OPENCODE_PASSWORD}"));
    let request = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: {host}:{port}\r\nAuthorization: Basic {auth}\r\nConnection: close\r\n\r\n"
    );
    stream
        .write_all(request.as_bytes())
        .await
        .expect("write raw request");
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .expect("read raw response");
    let text = String::from_utf8(response).expect("response utf8");
    let (head, body) = text.split_once("\r\n\r\n").expect("response split");
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .expect("response status");
    let json = serde_json::from_str(body).unwrap_or(Value::Null);
    (status, json)
}

#[test]
fn reverse_backoff_sequence_is_bounded_and_capped() {
    assert_eq!(mirror_backoff(0), Duration::from_secs(1));
    assert_eq!(mirror_backoff(1), Duration::from_secs(2));
    assert_eq!(mirror_backoff(2), Duration::from_secs(4));
    assert_eq!(mirror_backoff(3), Duration::from_secs(8));
    assert_eq!(mirror_backoff(4), Duration::from_secs(15));
    assert_eq!(mirror_backoff(5), Duration::from_secs(15));
    assert_eq!(mirror_backoff(u32::MAX), Duration::from_secs(15));
    assert_eq!(MIN_MIRROR_POLL_MS, 750);
    assert_eq!(MAX_MIRROR_POLL_MS, 5000);
    assert_eq!(MIN_MAX_CONCURRENT_MIRRORS, 1);
    assert_eq!(MAX_MAX_CONCURRENT_MIRRORS, 32);
    assert_eq!(MAX_MIRROR_TRACKED_CHATS, 256);
    assert_eq!(MIRROR_MESSAGE_PAGE_LIMIT, 200);
    assert_eq!(MIRROR_MAX_MESSAGE_PAGES, 4);
    assert_eq!(MIRROR_MAX_ORIGIN_LOOKUP_PAGES, 4);
    assert_eq!(
        MIRROR_MAX_IMAGE_BASE64_BYTES,
        usize::try_from((ghost_link_core::MAX_IMAGE_ATTACHMENT_BYTES).div_ceil(3) * 4).unwrap()
    );
    assert_eq!(signature_html("GhostLink"), SIGNATURE);
    assert_eq!(assistant_signature_html("GhostLink"), ASSISTANT_SIGNATURE);
    assert_eq!(
        signature_html("Desk-1"),
        "<i>└─ Отправлено с Desk-1.OpenCode.TUI</i>"
    );
    assert_eq!(
        assistant_signature_html("Desk-1"),
        "<i>└─ Ответ из Desk-1.OpenCode.TUI</i>"
    );
    assert_eq!(
        signature_html("A&B<C>"),
        "<i>└─ Отправлено с A&amp;B&lt;C&gt;.OpenCode.TUI</i>"
    );
    assert_eq!(
        assistant_signature_html("A&B<C>"),
        "<i>└─ Ответ из A&amp;B&lt;C&gt;.OpenCode.TUI</i>"
    );
}

#[test]
fn assistant_text_chunks_escape_chunk_and_use_distinct_signature_on_last_chunk() {
    assert!(build_assistant_text_chunks("", "GhostLink").is_empty());
    assert!(build_assistant_text_chunks("  \n\t", "GhostLink").is_empty());

    let short = build_assistant_text_chunks("a < b & c > d", "GhostLink");
    assert_eq!(short.len(), 1);
    assert_eq!(
        short[0],
        format!("a &lt; b &amp; c &gt; d\n{ASSISTANT_SIGNATURE}")
    );
    assert!(!short[0].contains(SIGNATURE));

    let long = format!("{}😀tail", "a".repeat(4500));
    let chunks = build_assistant_text_chunks(&long, "GhostLink");
    assert!(chunks.len() >= 2);
    assert_eq!(
        chunks.iter().map(|chunk| utf16_len(chunk)).max(),
        Some(MIRROR_MAX_TEXT_UTF16_UNITS)
    );
    for (index, chunk) in chunks.iter().enumerate() {
        assert!(utf16_len(chunk) <= MIRROR_MAX_TEXT_UTF16_UNITS);
        assert!(!chunk.contains('\u{FFFD}'));
        if index + 1 == chunks.len() {
            assert!(chunk.ends_with(ASSISTANT_SIGNATURE), "{chunk}");
            assert!(!chunk.contains(SIGNATURE), "{chunk}");
        } else {
            assert!(!chunk.contains(ASSISTANT_SIGNATURE), "{chunk}");
        }
    }
    let joined: String = chunks.concat();
    assert_eq!(
        joined
            .strip_suffix(&format!("\n{ASSISTANT_SIGNATURE}"))
            .unwrap(),
        long
    );
}

#[test]
fn text_chunks_escape_preserve_surrogates_and_put_signature_on_last_chunk_only() {
    assert!(build_text_chunks("", "GhostLink").is_empty());
    assert!(build_text_chunks("   \n\t", "GhostLink").is_empty());

    let short = build_text_chunks("a < b & c > d", "GhostLink");
    assert_eq!(short.len(), 1);
    assert_eq!(short[0], format!("a &lt; b &amp; c &gt; d\n{SIGNATURE}"));

    let long = format!("{}😀tail", "a".repeat(4500));
    let chunks = build_text_chunks(&long, "GhostLink");
    assert!(chunks.len() >= 2, "long text must chunk: {chunks:?}");
    assert_eq!(
        chunks.iter().map(|chunk| utf16_len(chunk)).max(),
        Some(4000)
    );
    for chunk in &chunks {
        assert!(utf16_len(chunk) <= MIRROR_MAX_TEXT_UTF16_UNITS);
        assert!(!chunk.contains('\u{FFFD}'));
    }
    for (index, chunk) in chunks.iter().enumerate() {
        if index + 1 == chunks.len() {
            assert!(chunk.ends_with(SIGNATURE), "{chunk}");
        } else {
            assert!(!chunk.contains(SIGNATURE), "{chunk}");
        }
    }
    let joined: String = chunks.concat();
    assert_eq!(joined.matches(SIGNATURE).count(), 1);
    assert!(joined.starts_with(&"a".repeat(100)));
    assert!(joined.contains("😀tail"));
    assert_eq!(
        joined.strip_suffix(&format!("\n{SIGNATURE}")).unwrap(),
        format!("{}😀tail", "a".repeat(4500))
    );

    let custom = build_text_chunks("custom", "Desk-1");
    assert_eq!(
        custom,
        vec!["custom\n<i>└─ Отправлено с Desk-1.OpenCode.TUI</i>".to_owned()]
    );

    let entities = build_text_chunks(&"&".repeat(1000), "GhostLink");
    assert!(entities.len() >= 2);
    for chunk in &entities {
        assert!(utf16_len(chunk) <= MIRROR_MAX_TEXT_UTF16_UNITS);
        assert!(!chunk.starts_with("amp;"), "{chunk}");
        assert!(!chunk.ends_with('&'), "{chunk}");
    }
    let joined_entities: String = entities.concat();
    assert_eq!(
        joined_entities
            .strip_suffix(&format!("\n{SIGNATURE}"))
            .unwrap(),
        "&amp;".repeat(1000)
    );
}

#[test]
fn cursor_selection_sorts_bootstraps_and_handles_missing_timestamps_safely() {
    let messages = vec![
        parse_message(user_message("msg_new", Some(300), "newest")),
        parse_message(assistant_message("msg_assistant", 250, "ignored")),
        parse_message(user_message("msg_mid", Some(200), "middle")),
        parse_message(user_message("msg_old", Some(100), "oldest")),
    ];
    let sorted = sorted_mirror_messages(&messages);
    assert_eq!(
        sorted
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        vec!["msg_old", "msg_mid", "msg_assistant", "msg_new"]
    );
    let missing_time_and_tie = vec![
        parse_message(user_message("msg_newest_tie", Some(200), "a")),
        parse_message(user_message("msg_tie_old", Some(200), "b")),
        parse_message(user_message("msg_no_time", None, "c")),
    ];
    let sorted = sorted_mirror_messages(&missing_time_and_tie);
    assert_eq!(
        sorted
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        vec!["msg_no_time", "msg_tie_old", "msg_newest_tie"]
    );

    let cursor = BridgeCursor {
        chat_id: CHAT_ID,
        session_id: SESSION_A.to_owned(),
        last_message_id: Some("msg_mid".to_owned()),
        last_created: Some(150),
        updated_at: 1,
    };
    let pending = select_pending_mirror_messages(&messages, &cursor);
    assert_eq!(
        pending
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        vec!["msg_assistant", "msg_new"]
    );

    let fallback_cursor = BridgeCursor {
        last_message_id: Some("msg_scrolled_off".to_owned()),
        last_created: Some(150),
        ..cursor.clone()
    };
    let pending = select_pending_mirror_messages(&messages, &fallback_cursor);
    assert_eq!(
        pending
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        vec!["msg_mid", "msg_assistant", "msg_new"]
    );

    let missing_time_after_cursor = vec![
        parse_message(user_message("msg_timed", Some(300), "a")),
        parse_message(user_message("msg_untimed", None, "b")),
    ];
    let pending = select_pending_mirror_messages(&missing_time_after_cursor, &fallback_cursor);
    assert_eq!(
        pending
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        vec!["msg_timed"]
    );

    let unfound_no_time = BridgeCursor {
        last_message_id: Some("msg_scrolled_off".to_owned()),
        last_created: None,
        ..cursor.clone()
    };
    assert!(select_pending_mirror_messages(&messages, &unfound_no_time).is_empty());

    let empty_marker = BridgeCursor {
        last_message_id: None,
        last_created: None,
        ..cursor
    };
    let pending = select_pending_mirror_messages(&messages, &empty_marker);
    assert_eq!(pending.len(), 4);
    assert_eq!(pending[0].id, "msg_old");

    assert_eq!(
        bootstrap_cursor(&messages),
        Some((Some("msg_new".to_owned()), Some(300)))
    );
    assert_eq!(
        bootstrap_cursor(&[parse_message(assistant_message("msg_a", 1, "x"))]),
        Some((Some("msg_a".to_owned()), Some(1)))
    );
    let malformed = vec![parse_message(json!({
        "id": "bad id",
        "type": "user",
        "text": "no cursor metadata"
    }))];
    assert_eq!(bootstrap_cursor(&malformed), None);

    let ignored_types = vec![
        parse_message(json!({
            "id": "msg_idle",
            "type": "idle",
            "time": { "created": 999 },
            "outcome": "succeeded"
        })),
        parse_message(json!({
            "id": "msg_system",
            "type": "system",
            "time": { "created": 998 },
            "text": "system text"
        })),
        parse_message(json!({
            "id": "msg_skill",
            "type": "skill",
            "time": { "created": 997 },
            "text": "skill text"
        })),
        parse_message(json!({
            "id": "msg_compaction",
            "type": "compaction",
            "time": { "created": 996 }
        })),
        parse_message(json!({
            "id": "msg_switch",
            "type": "model-switched",
            "time": { "created": 995 }
        })),
        parse_message(user_message("msg_keep", Some(10), "keep")),
    ];
    assert_eq!(
        sorted_mirror_messages(&ignored_types)
            .iter()
            .map(|message| message.id.as_str())
            .collect::<Vec<_>>(),
        vec!["msg_keep"]
    );
    assert_eq!(
        bootstrap_cursor(&ignored_types),
        Some((Some("msg_keep".to_owned()), Some(10)))
    );
}

#[test]
fn echo_detection_covers_markers_prefixes_and_ids() {
    for (id, text, expected) in [
        ("msg_normal", "hello", None),
        (
            "msg_marker",
            "hello\n└─ Отправлено из Telegram",
            Some("echo_marker"),
        ),
        (
            "msg_prefix",
            "  \n Отправлено из Telegram: old style",
            Some("echo_legacy_prefix"),
        ),
        ("msg_tg_12345", "legacy id", Some("echo_legacy_id")),
        ("msg_tg_abc", "not numeric", None),
        (
            "msg_0123456789abcdef0123456789abcdef",
            "daemon id",
            Some("echo_daemon_id"),
        ),
        (
            "msg_0123456789ABCDEF0123456789abcdef",
            "uppercase not daemon hex",
            None,
        ),
        ("msg_0123456789abcdef", "short", None),
        ("msg_tg_", "empty suffix", None),
    ] {
        let message = parse_message(user_message(id, Some(1), text));
        assert_eq!(telegram_origin_skip_reason(&message), expected, "{id}");
    }
    let marker_only = parse_message(user_message(
        "msg_x",
        Some(1),
        "text\n└─ Отправлено из Telegram\nmore",
    ));
    assert_eq!(
        telegram_origin_skip_reason(&marker_only),
        Some("echo_marker")
    );
}

#[test]
fn image_validation_filters_mime_magic_data_inline_and_count() {
    let valid_jpeg = image_file("image/jpeg", JPEG_BYTES, "a.jpg");
    let valid_png = image_file(" IMAGE/PNG ", PNG_BYTES, "b.png");
    let valid_webp = image_file("image/webp", WEBP_BYTES, "c.webp");
    let files: Vec<ghost_link_opencode::SessionFile> = serde_json::from_value(json!([
        valid_jpeg,
        { "data": STANDARD.encode(PNG_BYTES), "mime": "image/gif" },
        { "data": "", "mime": "image/png" },
        { "data": "!!!not-base64!!!", "mime": "image/png" },
        {
            "data": STANDARD.encode(PNG_BYTES),
            "mime": "image/jpeg"
        },
        {
            "data": STANDARD.encode(PNG_BYTES),
            "mime": "image/png",
            "source": { "type": "uri", "uri": "file:///secret" }
        },
        { "data": STANDARD.encode(PNG_BYTES) },
        valid_png,
        valid_webp,
        image_file("image/jpeg", JPEG_BYTES, "fourth.jpg"),
        image_file("image/jpeg", JPEG_BYTES, "fifth.jpg")
    ]))
    .expect("parse files");
    let validation = validate_mirror_images(&files);
    assert_eq!(validation.images.len(), 4);
    assert_eq!(validation.images[0].mime, ghost_link_core::ImageMime::Jpeg);
    assert_eq!(validation.images[1].mime, ghost_link_core::ImageMime::Png);
    assert_eq!(validation.images[2].mime, ghost_link_core::ImageMime::WebP);
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::UnsupportedMime.as_str()),
        Some(&1)
    );
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::MissingData.as_str()),
        Some(&1)
    );
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::MalformedBase64.as_str()),
        Some(&1)
    );
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::MagicMismatch.as_str()),
        Some(&1)
    );
    assert_eq!(
        validation.skipped.get(ImageSkipReason::NonInline.as_str()),
        Some(&1)
    );
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::MissingMime.as_str()),
        Some(&1)
    );
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::TooManyImages.as_str()),
        Some(&1)
    );

    let debug = format!("{:?}", validation.images[0]);
    assert!(!debug.contains("MIRROR-JPEG-DATA"), "{debug}");
    assert!(debug.contains("bytes_len"), "{debug}");

    let oversized_encoded = vec![ghost_link_opencode::SessionFile {
        data: "A".repeat(MIRROR_MAX_IMAGE_BASE64_BYTES + 1),
        mime: Some("image/jpeg".to_owned()),
        name: None,
        source: None,
    }];
    let validation = validate_mirror_images(&oversized_encoded);
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::EncodedTooLarge.as_str()),
        Some(&1)
    );

    let oversized_decoded_bytes =
        vec![0u8; usize::try_from(ghost_link_core::MAX_IMAGE_ATTACHMENT_BYTES).unwrap() + 1];
    let oversized_decoded = vec![ghost_link_opencode::SessionFile {
        data: STANDARD.encode(&oversized_decoded_bytes),
        mime: Some("image/jpeg".to_owned()),
        name: None,
        source: None,
    }];
    let validation = validate_mirror_images(&oversized_decoded);
    assert_eq!(
        validation
            .skipped
            .get(ImageSkipReason::DecodedTooLarge.as_str()),
        Some(&1)
    );
}

#[tokio::test]
async fn bootstrap_includes_newest_assistant_and_forwards_later_user_and_assistant() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_old", Some(100), "old history must not forward"),
            assistant_message("msg_old_a", 110, "assistant history")
        ]),
    );
    rig.cycle().await;
    assert!(rig.telegram.requests().is_empty());
    let cursor = rig.cursor(SESSION_A).expect("bootstrap cursor row");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_old_a"));
    assert_eq!(cursor.last_created, Some(110));

    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_new", Some(200), "hello <world> & friends"),
            assistant_message("msg_assistant", 210, "assistant reply"),
            assistant_message("msg_old_a", 110, "assistant history"),
            user_message("msg_old", Some(100), "old history must not forward")
        ]),
    );
    rig.cycle().await;
    let expected_user = format!(
        "hello &lt;world&gt; &amp; friends\n{}",
        signature_html("GhostLink")
    );
    let expected_assistant = format!("assistant reply\n{}", assistant_signature_html("GhostLink"));
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![expected_user, expected_assistant]
    );
    let sent = rig.telegram.sent_messages();
    assert_eq!(sent[0]["parse_mode"], "HTML");
    assert_eq!(sent[0]["chat_id"], CHAT_ID);
    assert_eq!(sent[1]["parse_mode"], "HTML");
    let cursor = rig.cursor(SESSION_A).expect("cursor");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_assistant"));
    assert_eq!(cursor.last_created, Some(210));

    // Polling again with no new messages sends nothing.
    let requests_before = rig.telegram.requests().len();
    rig.cycle().await;
    assert_eq!(rig.telegram.requests().len(), requests_before);
}

#[tokio::test]
async fn echo_users_skip_and_tui_assistant_mirrors_with_assistant_signature() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    assert!(rig.telegram.requests().is_empty());

    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_message("msg_assistant", 700, "assistant TUI reply"),
            user_message("msg_real", Some(600), "real user text"),
            user_message("msg_tg_55", Some(400), "legacy telegram marker"),
            user_message(
                "msg_0123456789abcdef0123456789abcdef",
                Some(300),
                "daemon prompt id"
            ),
            user_message("msg_marker", Some(250), "text\n└─ Отправлено из Telegram"),
            user_message(
                "msg_legacy_prefix",
                Some(240),
                "  Отправлено из Telegram: legacy"
            ),
            user_message("msg_unsupported", Some(230), "   \n\t"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            format!("real user text\n{SIGNATURE}"),
            format!("assistant TUI reply\n{ASSISTANT_SIGNATURE}")
        ]
    );
    let cursor = rig.cursor(SESSION_A).expect("cursor advanced");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_assistant"));
    assert_eq!(cursor.last_created, Some(700));
}

#[tokio::test]
async fn partial_assistant_blocks_cursor_until_finalized_and_mirrors_once() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;

    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_message_with_finish("msg_partial", 300, "partial text", None),
            user_message("msg_prompt", Some(200), "tui prompt"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("tui prompt\n{SIGNATURE}")]
    );
    let cursor = rig.cursor(SESSION_A).expect("cursor");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_prompt"));
    assert_eq!(cursor.last_created, Some(200));

    // Still partial on the next poll: no assistant send, no cursor advance.
    let requests_before = rig.telegram.requests().len();
    rig.cycle().await;
    assert_eq!(rig.telegram.requests().len(), requests_before);
    let cursor = rig.cursor(SESSION_A).expect("cursor");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_prompt"));

    // Finalized: mirrored once with the assistant signature.
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_message("msg_partial", 300, "final <answer> & done"),
            user_message("msg_prompt", Some(200), "tui prompt"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            format!("tui prompt\n{SIGNATURE}"),
            format!("final &lt;answer&gt; &amp; done\n{ASSISTANT_SIGNATURE}")
        ]
    );
    let cursor = rig.cursor(SESSION_A).expect("cursor finalized");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_partial"));
    assert_eq!(cursor.last_created, Some(300));

    let requests_before = rig.telegram.requests().len();
    rig.cycle().await;
    assert_eq!(rig.telegram.requests().len(), requests_before);
}

#[tokio::test]
async fn empty_and_tool_only_assistant_messages_skip_and_advance_cursor() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    let logs = LogCapture::start();
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_parts_message(
                "msg_visible",
                400,
                json!([
                    { "type": "reasoning", "text": "hidden reasoning" },
                    { "type": "tool", "name": "shell" },
                    { "type": "text", "text": "visible <text>" }
                ]),
                Some("stop")
            ),
            assistant_parts_message(
                "msg_whitespace",
                300,
                json!([{ "type": "text", "text": "  \n\t" }]),
                Some("stop")
            ),
            assistant_parts_message(
                "msg_tool_only",
                200,
                json!([
                    { "type": "reasoning", "text": "secret reasoning" },
                    { "type": "tool", "name": "shell" }
                ]),
                Some("tool-calls")
            ),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("visible &lt;text&gt;\n{ASSISTANT_SIGNATURE}")]
    );
    let cursor = rig.cursor(SESSION_A).expect("cursor");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_visible"));
    assert_eq!(cursor.last_created, Some(400));
    let captured = logs.contents();
    assert!(captured.contains("empty_assistant_text"), "{captured}");
    assert!(!captured.contains("secret reasoning"), "{captured}");
    assert!(!captured.contains("hidden reasoning"), "{captured}");
    assert!(!captured.contains("visible &lt;text&gt;"), "{captured}");
    assert!(!captured.contains("<text>"), "{captured}");
}

#[tokio::test]
async fn telegram_origin_prompt_skips_all_assistant_entries_until_next_user() {
    for (case, user_id, user_text) in [
        (
            "daemon_id",
            "msg_0123456789abcdef0123456789abcdef",
            "tg prompt",
        ),
        (
            "bridge_marker",
            "msg_bridge_prompt",
            "bridge prompt\n└─ Отправлено из Telegram",
        ),
    ] {
        let rig = MirrorRig::new().await;
        rig.opencode.set_messages(
            SESSION_A,
            json!([user_message("msg_seed", Some(10), "seed")]),
        );
        rig.cycle().await;
        let logs = LogCapture::start();
        rig.opencode.set_messages(
            SESSION_A,
            json!([
                assistant_message("msg_tg_final", 600, "duplicate final answer"),
                assistant_message_with_finish(
                    "msg_tg_tool",
                    500,
                    "tool step text must also skip",
                    Some("tool-calls")
                ),
                user_message(user_id, Some(400), user_text),
                user_message("msg_seed", Some(10), "seed")
            ]),
        );
        rig.cycle().await;
        assert!(rig.telegram.sent_texts().is_empty(), "{case}");
        let cursor = rig.cursor(SESSION_A).expect("cursor advanced");
        assert_eq!(
            cursor.last_message_id.as_deref(),
            Some("msg_tg_final"),
            "{case}"
        );
        assert_eq!(cursor.last_created, Some(600), "{case}");
        let captured = logs.contents();
        assert!(
            captured.contains("assistant_telegram_origin"),
            "{case}: {captured}"
        );

        rig.opencode.set_messages(
            SESSION_A,
            json!([
                assistant_message("msg_after_a", 710, "after TUI reply"),
                user_message("msg_after", Some(700), "next TUI prompt"),
                assistant_message("msg_tg_final", 600, "duplicate final answer"),
                user_message(user_id, Some(400), user_text),
                user_message("msg_seed", Some(10), "seed")
            ]),
        );
        rig.cycle().await;
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![
                format!("next TUI prompt\n{SIGNATURE}"),
                format!("after TUI reply\n{ASSISTANT_SIGNATURE}")
            ],
            "{case}"
        );
        assert_eq!(
            rig.cursor(SESSION_A)
                .expect("cursor")
                .last_message_id
                .as_deref(),
            Some("msg_after_a"),
            "{case}"
        );
    }
}

#[tokio::test]
async fn tui_tool_chain_mirrors_finalized_text_entries_once_and_ignores_assistant_images() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;

    let mut final_assistant = assistant_message("msg_final", 500, "final <text>");
    final_assistant["files"] = json!([image_file(
        "image/png",
        PNG_BYTES,
        "assistant-secret-image.png"
    )]);
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            final_assistant,
            assistant_message_with_finish("msg_step_visible", 400, "step text", Some("tool-calls")),
            assistant_parts_message(
                "msg_step_empty",
                300,
                json!([{ "type": "tool", "name": "shell" }]),
                Some("tool-calls")
            ),
            user_message("msg_prompt", Some(200), "TUI prompt"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            format!("TUI prompt\n{SIGNATURE}"),
            format!("step text\n{ASSISTANT_SIGNATURE}"),
            format!("final &lt;text&gt;\n{ASSISTANT_SIGNATURE}"),
        ]
    );
    assert!(rig.telegram.sent_photos().is_empty());
    let cursor = rig.cursor(SESSION_A).expect("cursor");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_final"));
    assert_eq!(cursor.last_created, Some(500));

    let requests_before = rig.telegram.requests().len();
    rig.cycle().await;
    assert_eq!(rig.telegram.requests().len(), requests_before);
}

#[tokio::test]
async fn images_send_in_order_with_escaped_caption_and_unsupported_skipped() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    assert!(rig.telegram.requests().is_empty());

    let files = json!([
        image_file("image/png", PNG_BYTES, "secret-first.png"),
        { "data": STANDARD.encode(PNG_BYTES), "mime": "image/jpeg" },
        image_file("image/jpeg", JPEG_BYTES, "secret-second.jpg"),
        image_file("image/webp", WEBP_BYTES, "secret-third.webp"),
        image_file("image/jpeg", JPEG_BYTES, "secret-fourth.jpg"),
        image_file("image/png", PNG_BYTES, "secret-fifth.png"),
        { "data": STANDARD.encode(PNG_BYTES), "mime": "application/pdf" }
    ]);
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message_with_files("msg_images", Some(200), Some("caption <b> & text"), files),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;

    assert!(rig.telegram.sent_messages().is_empty(), "text fits caption");
    let photos = rig.telegram.sent_photos();
    assert_eq!(photos.len(), 4);
    assert_eq!(photos[0].chat_id, CHAT_ID);
    assert_eq!(photos[0].filename, "image.png");
    assert_eq!(photos[0].content_type, "image/png");
    assert_eq!(photos[0].bytes, PNG_BYTES);
    assert_eq!(
        photos[0].caption.as_deref(),
        Some(
            format!(
                "caption &lt;b&gt; &amp; text\n{}",
                signature_html("GhostLink")
            )
            .as_str()
        )
    );
    assert_eq!(photos[0].parse_mode.as_deref(), Some("HTML"));
    assert_eq!(photos[1].filename, "image.jpg");
    assert_eq!(photos[1].bytes, JPEG_BYTES);
    assert_eq!(photos[1].caption, None);
    assert_eq!(photos[1].parse_mode, None);
    assert_eq!(photos[2].filename, "image.webp");
    assert_eq!(photos[2].bytes, WEBP_BYTES);
    assert_eq!(photos[2].caption, None);
    assert_eq!(photos[3].filename, "image.jpg");
    assert_eq!(photos[3].bytes, JPEG_BYTES);
    assert_eq!(photos[3].caption, None);
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_images")
    );
}

#[tokio::test]
async fn transient_photo_failure_retains_cursor_and_retries_without_leaking() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message_with_files(
                "msg_photo_retry",
                Some(200),
                Some("retry photo caption"),
                json!([image_file("image/png", PNG_BYTES, "private-retry.png")])
            ),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    let logs = LogCapture::start();
    rig.telegram
        .fail_next_photo(503, "photo failed test-token retry photo caption");
    rig.cycle().await;
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_seed")
    );
    assert_eq!(rig.telegram.sent_photos().len(), 1);
    tokio::time::sleep(Duration::from_millis(20)).await;
    rig.cycle().await;
    assert_eq!(rig.telegram.sent_photos().len(), 2);
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_photo_retry")
    );
    let captured = logs.contents();
    assert!(captured.contains("status=503"), "{captured}");
    for secret in [
        TEST_TELEGRAM_TOKEN,
        "retry photo caption",
        "private-retry.png",
        STANDARD.encode(PNG_BYTES).as_str(),
    ] {
        assert!(
            !captured.contains(secret),
            "log leaked {secret}: {captured}"
        );
    }
}

#[tokio::test]
async fn long_text_with_images_uses_signature_caption_then_text_chunks() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    let long_text = "x".repeat(MIRROR_MAX_CAPTION_UTF16_UNITS + 3500);
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message_with_files(
                "msg_long_images",
                Some(200),
                Some(&long_text),
                json!([
                    image_file("image/png", PNG_BYTES, "one.png"),
                    image_file("image/jpeg", JPEG_BYTES, "two.jpg")
                ])
            ),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;

    let photos = rig.telegram.sent_photos();
    assert_eq!(photos.len(), 2);
    assert_eq!(photos[0].caption.as_deref(), Some(SIGNATURE));
    assert_eq!(photos[0].parse_mode.as_deref(), Some("HTML"));
    assert_eq!(photos[1].caption, None);
    assert_eq!(photos[1].parse_mode, None);

    let texts = rig.telegram.sent_texts();
    assert!(
        texts.len() >= 2,
        "long overflow text must chunk: {}",
        texts.len()
    );
    for text in &texts {
        assert!(utf16_len(text) <= MIRROR_MAX_TEXT_UTF16_UNITS);
        assert!(!text.contains(SIGNATURE) || text.ends_with(SIGNATURE));
    }
    assert!(texts.last().unwrap().ends_with(SIGNATURE));
    assert_eq!(
        texts
            .join("")
            .strip_suffix(&format!("\n{SIGNATURE}"))
            .unwrap(),
        long_text
    );
    let requests = rig.telegram.requests();
    let first_photo = requests
        .iter()
        .position(|request| request.path() == "/bottest-token/sendPhoto")
        .expect("photo request");
    let first_text = requests
        .iter()
        .position(|request| request.path() == "/bottest-token/sendMessage")
        .expect("text request");
    assert!(
        first_photo < first_text,
        "photos precede overflow text chunks"
    );

    // Text plus only an unsupported attachment still mirrors the text.
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message_with_files(
                "msg_text_unsupported",
                Some(300),
                Some("still mirrored text"),
                json!([{ "data": STANDARD.encode(b"GIF89a"), "mime": "image/gif" }])
            ),
            user_message_with_files("msg_long_images", Some(200), Some(&long_text), json!([])),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("still mirrored text\n{SIGNATURE}").as_str())
    );
}

#[tokio::test]
async fn unsupported_only_messages_skip_permanently_and_advance_cursor() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message_with_files(
                "msg_unsupported_only",
                Some(200),
                Some("  \n "),
                json!([
                    { "data": STANDARD.encode(PNG_BYTES), "mime": "image/jpeg" },
                    { "data": STANDARD.encode(PNG_BYTES), "mime": "application/pdf" }
                ])
            ),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert!(rig.telegram.requests().is_empty());
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_unsupported_only")
    );
}

#[tokio::test]
async fn transient_send_failure_retains_cursor_and_retries_after_backoff() {
    let telegram = MockTelegram::start().await;
    let opencode = MockOpencode::start().await;
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
    let control = MirrorControl::new();
    {
        let store = lock_store(&store);
        store.set_mode(CHAT_ID, ChatMode::Bridge).expect("mode");
        store.set_project(CHAT_ID, PROJECT_NAME).expect("project");
        store.set_session(CHAT_ID, SESSION_A).expect("session");
        store
            .upsert_cursor(CHAT_ID, SESSION_A, Some("msg_seed"), Some(10))
            .expect("cursor");
    }
    opencode.put_session(available_session(SESSION_A));
    opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_new", Some(20), "retry me secret text"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    let worker = MirrorWorker::with_test_timing(
        Arc::new(telegram.client()),
        Arc::new(opencode.client()),
        Arc::clone(&store),
        projects(),
        &[OWNER_ID],
        config(),
        control.clone(),
        Duration::from_millis(5),
        [Duration::from_millis(20); 5],
    );
    let logs = LogCapture::start();
    telegram.fail_next_send(500, "mock failed with test-token secret text");
    worker.run_cycle_for_test().await;
    assert!(telegram.successful_sent_messages().is_empty());
    assert_eq!(
        lock_store(&store)
            .get_cursor(CHAT_ID, SESSION_A)
            .expect("cursor")
            .unwrap()
            .last_message_id
            .as_deref(),
        Some("msg_seed")
    );
    // Immediate re-poll is suppressed by backoff.
    let request_count = opencode.requests().len();
    worker.run_cycle_for_test().await;
    assert_eq!(opencode.requests().len(), request_count);
    assert!(telegram.successful_sent_messages().is_empty());

    tokio::time::sleep(Duration::from_millis(30)).await;
    worker.run_cycle_for_test().await;
    let successful_texts: Vec<String> = telegram
        .successful_sent_messages()
        .into_iter()
        .filter_map(|body| body.get("text").and_then(Value::as_str).map(str::to_owned))
        .collect();
    assert_eq!(
        successful_texts,
        vec![format!("retry me secret text\n{SIGNATURE}")]
    );
    assert_eq!(
        lock_store(&store)
            .get_cursor(CHAT_ID, SESSION_A)
            .expect("cursor")
            .unwrap()
            .last_message_id
            .as_deref(),
        Some("msg_new")
    );
    let captured = logs.contents();
    assert!(captured.contains("error_kind=\"api\""), "{captured}");
    assert!(captured.contains("status=500"), "{captured}");
    assert!(!captured.contains("retry me secret text"), "{captured}");
    assert!(!captured.contains("test-token"), "{captured}");
    assert!(!captured.contains(SIGNATURE), "{captured}");
    assert!(!captured.contains(PROJECT_DIR), "{captured}");
}

#[tokio::test]
async fn backoff_attempt_resets_after_a_successful_cycle() {
    let telegram = MockTelegram::start().await;
    let opencode = MockOpencode::start().await;
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
    {
        let store = lock_store(&store);
        store.set_mode(CHAT_ID, ChatMode::Bridge).expect("mode");
        store.set_project(CHAT_ID, PROJECT_NAME).expect("project");
        store.set_session(CHAT_ID, SESSION_A).expect("session");
        store
            .upsert_cursor(CHAT_ID, SESSION_A, Some("msg_seed"), Some(10))
            .expect("cursor");
    }
    opencode.put_session(available_session(SESSION_A));
    opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_new", Some(20), "eventual success"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    opencode.fail_session_messages(500);
    let worker = MirrorWorker::with_test_timing(
        Arc::new(telegram.client()),
        Arc::new(opencode.client()),
        Arc::clone(&store),
        projects(),
        &[OWNER_ID],
        config(),
        MirrorControl::new(),
        Duration::from_millis(5),
        [
            Duration::from_millis(10),
            Duration::from_millis(30),
            Duration::from_millis(30),
            Duration::from_millis(30),
            Duration::from_millis(30),
        ],
    );
    let logs = LogCapture::start();
    worker.run_cycle_for_test().await; // attempt 0, backoff 10 ms
    tokio::time::sleep(Duration::from_millis(15)).await;
    worker.run_cycle_for_test().await; // attempt 1, backoff 30 ms
    let requests = opencode.requests().len();
    worker.run_cycle_for_test().await; // suppressed by backoff
    assert_eq!(opencode.requests().len(), requests);
    tokio::time::sleep(Duration::from_millis(35)).await;
    opencode.allow_session_messages();
    worker.run_cycle_for_test().await; // success resets attempt
    assert_eq!(
        telegram.sent_texts(),
        vec![format!("eventual success\n{SIGNATURE}")]
    );

    // A later failure starts over from attempt 0 instead of continuing at 2.
    opencode.fail_session_messages(500);
    worker.run_cycle_for_test().await;
    let captured = logs.contents();
    assert!(
        captured.matches("reverse mirror backing off").count() >= 3,
        "{captured}"
    );
    assert!(
        captured.matches("attempt=0").count() >= 2,
        "success must reset backoff attempt: {captured}"
    );
    assert!(captured.contains("attempt=1"), "{captured}");
}

#[tokio::test]
async fn unavailable_session_pauses_once_without_spam_and_control_resumes() {
    for (case, mutate) in [("404", 0), ("archived", 1), ("location", 2)] {
        let rig = MirrorRig::new().await;
        match mutate {
            0 => {
                rig.opencode.remove_session(SESSION_A);
            }
            1 => {
                rig.opencode.put_session(json!({
                    "id": SESSION_A,
                    "archived": true,
                    "location": { "directory": PROJECT_DIR }
                }));
            }
            _ => {
                rig.opencode.put_session(json!({
                    "id": SESSION_A,
                    "location": { "directory": "/tmp/ghostlink-test-project/./" }
                }));
            }
        }
        rig.cycle().await;
        assert_eq!(
            rig.status_line(Some(SESSION_A)),
            "Mirror: paused: session unavailable",
            "{case}"
        );
        assert_eq!(
            rig.telegram.sent_texts(),
            vec![MIRROR_PAUSED_NOTICE.to_owned()],
            "{case}"
        );
        let get_count = rig.opencode.session_get_requests().len();
        rig.cycle().await;
        assert_eq!(
            rig.opencode.session_get_requests().len(),
            get_count,
            "{case}: paused chat must not be polled"
        );
        assert_eq!(
            rig.telegram.sent_texts().len(),
            1,
            "{case}: pause notice must not spam"
        );

        rig.opencode.put_session(available_session(SESSION_A));
        rig.opencode.set_messages(
            SESSION_A,
            json!([user_message("msg_resume", Some(30), "after resume")]),
        );
        rig.control.request_recheck(CHAT_ID);
        assert_eq!(rig.status_line(Some(SESSION_A)), "Mirror: active", "{case}");
        rig.cycle().await;
        assert_eq!(
            rig.telegram.sent_texts().len(),
            1,
            "{case}: bootstrap sends no text"
        );
        assert!(rig.cursor(SESSION_A).is_some(), "{case}");
        rig.opencode.set_messages(
            SESSION_A,
            json!([
                user_message("msg_after", Some(40), "mirrored after resume"),
                user_message("msg_resume", Some(30), "after resume")
            ]),
        );
        rig.cycle().await;
        assert_eq!(
            rig.telegram.sent_texts().last().map(String::as_str),
            Some(format!("mirrored after resume\n{SIGNATURE}").as_str()),
            "{case}"
        );
    }
}

#[tokio::test]
async fn transient_backend_errors_back_off_without_pausing() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    let seed_cursor = rig.cursor(SESSION_A).expect("seed cursor");
    rig.opencode.fail_session_messages(503);
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_new", Some(20), "new"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.status_line(Some(SESSION_A)),
        "Mirror: active",
        "transient 5xx must not pause"
    );
    assert!(rig.telegram.sent_texts().is_empty());
    assert_eq!(rig.cursor(SESSION_A).as_ref(), Some(&seed_cursor));
    let requests = rig.opencode.requests().len();
    rig.cycle().await;
    assert_eq!(
        rig.opencode.requests().len(),
        requests,
        "backoff suppresses immediate retry"
    );
    assert!(rig.telegram.sent_texts().is_empty());
}

#[tokio::test]
async fn pult_bound_session_mirrors_while_unbound_chats_do_not_poll_or_send() {
    let rig = MirrorRig::new().await;
    lock_store(&rig.store)
        .set_mode(CHAT_ID, ChatMode::Pult)
        .expect("pult");
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    assert!(rig.telegram.requests().is_empty());
    assert_eq!(
        rig.control
            .state_for(CHAT_ID, ChatMode::Pult, Some(SESSION_A))
            .status_line(),
        "Mirror: active"
    );

    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_message("msg_pult_a", 30, "pult assistant reply"),
            user_message("msg_new", Some(20), "pult mirrors too"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            format!("pult mirrors too\n{SIGNATURE}"),
            format!("pult assistant reply\n{ASSISTANT_SIGNATURE}")
        ]
    );
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("pult cursor")
            .last_message_id
            .as_deref(),
        Some("msg_pult_a")
    );

    // Clearing the bound session disables mirroring in both modes.
    for mode in [ChatMode::Pult, ChatMode::Bridge] {
        lock_store(&rig.store)
            .set_mode(CHAT_ID, mode)
            .expect("mode");
        lock_store(&rig.store)
            .clear_session(CHAT_ID)
            .expect("clear session");
        let opencode_requests = rig.opencode.requests().len();
        let telegram_requests = rig.telegram.requests().len();
        rig.cycle().await;
        assert_eq!(rig.opencode.requests().len(), opencode_requests);
        assert_eq!(rig.telegram.requests().len(), telegram_requests);
        assert_eq!(rig.status_line(None), "Mirror: disabled");
        assert_eq!(
            rig.control.state_for(CHAT_ID, mode, None).status_line(),
            "Mirror: disabled"
        );
    }
}

#[tokio::test]
async fn pult_bound_session_mirrors_long_finalized_assistant_with_chunks() {
    let rig = MirrorRig::new().await;
    lock_store(&rig.store)
        .set_mode(CHAT_ID, ChatMode::Pult)
        .expect("pult");
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    let long_text = format!("{}😀tail", "a".repeat(4500));
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_message("msg_long_a", 300, &long_text),
            user_message("msg_prompt", Some(200), "pult prompt"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    let texts = rig.telegram.sent_texts();
    assert_eq!(
        texts.first().map(String::as_str),
        Some(format!("pult prompt\n{SIGNATURE}").as_str())
    );
    let assistant_chunks = &texts[1..];
    assert!(assistant_chunks.len() >= 2, "{assistant_chunks:?}");
    for chunk in assistant_chunks {
        assert!(utf16_len(chunk) <= MIRROR_MAX_TEXT_UTF16_UNITS);
    }
    for (index, chunk) in assistant_chunks.iter().enumerate() {
        if index + 1 == assistant_chunks.len() {
            assert!(chunk.ends_with(ASSISTANT_SIGNATURE), "{chunk}");
            assert!(!chunk.contains(SIGNATURE), "{chunk}");
        } else {
            assert!(!chunk.contains(ASSISTANT_SIGNATURE), "{chunk}");
        }
    }
    let joined: String = assistant_chunks.concat();
    assert_eq!(
        joined
            .strip_suffix(&format!("\n{ASSISTANT_SIGNATURE}"))
            .unwrap(),
        long_text
    );
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_long_a")
    );
}

#[tokio::test]
async fn paginated_origin_lookup_resolves_tui_and_telegram_origin() {
    for (case, user_id, user_text, expect_mirror) in [
        ("tui", "msg_tui_user", "earlier TUI prompt", true),
        (
            "daemon_id",
            "msg_0123456789abcdef0123456789abcdef",
            "earlier telegram prompt",
            false,
        ),
        (
            "bridge_marker",
            "msg_earlier_telegram",
            "earlier\n└─ Отправлено из Telegram",
            false,
        ),
    ] {
        let rig = MirrorRig::new().await;
        lock_store(&rig.store)
            .upsert_cursor(CHAT_ID, SESSION_A, Some("msg_cursor"), Some(900))
            .expect("cursor");
        let mut messages = vec![
            assistant_message("msg_final", 1000, "final from TUI"),
            assistant_message("msg_cursor", 900, "already seen"),
        ];
        for index in 2..200 {
            messages.push(assistant_message(
                &format!("msg_page1_{index}"),
                800 - i64::from(index),
                "older page one assistant",
            ));
        }
        messages.push(user_message(user_id, Some(50), user_text));
        rig.opencode.set_messages(SESSION_A, Value::Array(messages));

        let logs = LogCapture::start();
        rig.cycle().await;
        if expect_mirror {
            assert_eq!(
                rig.telegram.sent_texts(),
                vec![format!("final from TUI\n{ASSISTANT_SIGNATURE}")],
                "{case}"
            );
        } else {
            assert!(rig.telegram.sent_texts().is_empty(), "{case}");
            assert!(
                logs.contents().contains("assistant_telegram_origin"),
                "{case}: {}",
                logs.contents()
            );
        }
        assert_eq!(
            rig.cursor(SESSION_A)
                .expect("cursor")
                .last_message_id
                .as_deref(),
            Some("msg_final"),
            "{case}"
        );
        let message_requests: Vec<MockRequest> = rig
            .opencode
            .requests()
            .into_iter()
            .filter(|request| request.path() == format!("/api/session/{SESSION_A}/message"))
            .collect();
        assert_eq!(message_requests.len(), 2, "{case}");
        let first_query = request_query(&message_requests[0]);
        assert_eq!(
            first_query.get("limit").map(String::as_str),
            Some("200"),
            "{case}"
        );
        assert_eq!(
            first_query.get("order").map(String::as_str),
            Some("desc"),
            "{case}"
        );
        assert!(!first_query.contains_key("cursor"), "{case}");
        assert!(!first_query.contains_key("type"), "{case}");
        let second_query = request_query(&message_requests[1]);
        assert_eq!(
            second_query.get("limit").map(String::as_str),
            Some("200"),
            "{case}"
        );
        assert!(second_query.contains_key("cursor"), "{case}");
        assert!(!second_query.contains_key("order"), "{case}");
        assert!(!second_query.contains_key("type"), "{case}");
    }
}

#[tokio::test]
async fn paginated_origin_lookup_spans_multiple_unfiltered_cursor_pages() {
    let rig = MirrorRig::new().await;
    lock_store(&rig.store)
        .upsert_cursor(CHAT_ID, SESSION_A, Some("msg_cursor"), Some(1900))
        .expect("cursor");
    let mut messages = vec![
        assistant_message("msg_final", 2000, "final from multi page"),
        assistant_message("msg_cursor", 1900, "already seen"),
    ];
    for index in 2..450 {
        messages.push(assistant_message(
            &format!("msg_older_{index}"),
            1800 - i64::from(index),
            "tool step assistant",
        ));
    }
    messages.push(user_message("msg_tui_user", Some(50), "earlier TUI prompt"));
    rig.opencode.set_messages(SESSION_A, Value::Array(messages));

    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("final from multi page\n{ASSISTANT_SIGNATURE}")]
    );
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_final")
    );

    let message_requests: Vec<MockRequest> = rig
        .opencode
        .requests()
        .into_iter()
        .filter(|request| request.path() == format!("/api/session/{SESSION_A}/message"))
        .collect();
    assert_eq!(message_requests.len(), 3);
    let first_query = request_query(&message_requests[0]);
    assert_eq!(first_query.get("order").map(String::as_str), Some("desc"));
    assert!(!first_query.contains_key("cursor"));
    let mut seen_cursors = Vec::new();
    for request in &message_requests[1..] {
        let query = request_query(request);
        let cursor = query.get("cursor").cloned().expect("origin lookup cursor");
        seen_cursors.push(cursor);
        assert!(!query.contains_key("order"));
        assert!(!query.contains_key("type"));
        assert_eq!(query.get("limit").map(String::as_str), Some("200"));
    }
    assert_ne!(seen_cursors[0], seen_cursors[1]);
}

#[tokio::test]
async fn mock_message_pagination_rejects_cursor_with_order_and_type_mismatch() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_a", Some(30), "newest user"),
            user_message("msg_b", Some(20), "second user"),
            user_message("msg_old", Some(10), "old user")
        ]),
    );
    let base = rig.opencode.url();

    let first = mock_message_target(SESSION_A, &[("limit", "1"), ("order", "desc")]);
    let (status, body) = mock_raw_get(&base, &first).await;
    assert_eq!(status, 200, "{body}");
    let cursor = body["cursor"]["next"]
        .as_str()
        .expect("first page cursor")
        .to_owned();

    let invalid_order = mock_message_target(
        SESSION_A,
        &[("limit", "1"), ("order", "desc"), ("cursor", &cursor)],
    );
    let (status, body) = mock_raw_get(&base, &invalid_order).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["_tag"], json!("InvalidCursorError"));
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("Cursor cannot be combined with order"),
        "{body}"
    );

    let mismatched_type = mock_message_target(
        SESSION_A,
        &[("limit", "1"), ("type", "user"), ("cursor", &cursor)],
    );
    let (status, body) = mock_raw_get(&base, &mismatched_type).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["_tag"], json!("InvalidCursorError"));
    assert!(
        body["message"]
            .as_str()
            .unwrap_or_default()
            .contains("type must stay the same"),
        "{body}"
    );

    let valid_follow = mock_message_target(SESSION_A, &[("limit", "1"), ("cursor", &cursor)]);
    let (status, body) = mock_raw_get(&base, &valid_follow).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"][0]["id"], json!("msg_b"));

    let filtered_first = mock_message_target(
        SESSION_A,
        &[("limit", "1"), ("order", "desc"), ("type", "user")],
    );
    let (status, body) = mock_raw_get(&base, &filtered_first).await;
    assert_eq!(status, 200, "{body}");
    let filtered_cursor = body["cursor"]["next"]
        .as_str()
        .expect("filtered cursor")
        .to_owned();
    let filtered_same = mock_message_target(
        SESSION_A,
        &[
            ("limit", "1"),
            ("type", "user"),
            ("cursor", &filtered_cursor),
        ],
    );
    let (status, body) = mock_raw_get(&base, &filtered_same).await;
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["data"][0]["id"], json!("msg_b"));
    let filtered_missing_type =
        mock_message_target(SESSION_A, &[("limit", "1"), ("cursor", &filtered_cursor)]);
    let (status, body) = mock_raw_get(&base, &filtered_missing_type).await;
    assert_eq!(status, 400, "{body}");
    assert_eq!(body["_tag"], json!("InvalidCursorError"));
}

#[tokio::test]
async fn unknown_origin_assistant_skips_safely_and_advances_cursor() {
    let rig = MirrorRig::new().await;
    lock_store(&rig.store)
        .upsert_cursor(CHAT_ID, SESSION_A, Some("msg_older"), Some(10))
        .expect("cursor");
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_message("msg_new", 20, "assistant without preceding user"),
            assistant_message("msg_older", 10, "older assistant")
        ]),
    );
    let logs = LogCapture::start();
    rig.cycle().await;
    assert!(rig.telegram.requests().is_empty());
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_new")
    );
    let captured = logs.contents();
    assert!(captured.contains("assistant_origin_unknown"), "{captured}");
    assert!(
        !captured.contains("assistant without preceding user"),
        "{captured}"
    );
}

#[tokio::test]
async fn message_pagination_and_origin_lookup_are_bounded() {
    let rig = MirrorRig::new().await;
    lock_store(&rig.store)
        .upsert_cursor(CHAT_ID, SESSION_A, None, Some(0))
        .expect("empty-id cursor");
    rig.opencode.set_messages(
        SESSION_A,
        json!([assistant_message("msg_only", 10, "assistant text")]),
    );
    rig.opencode.set_force_message_next_cursor(true);
    let logs = LogCapture::start();
    rig.cycle().await;
    assert!(rig.telegram.requests().is_empty());
    let message_requests = rig
        .opencode
        .requests()
        .into_iter()
        .filter(|request| request.path() == format!("/api/session/{SESSION_A}/message"))
        .count();
    assert_eq!(
        message_requests,
        MIRROR_MAX_MESSAGE_PAGES + MIRROR_MAX_ORIGIN_LOOKUP_PAGES
    );
    assert!(
        logs.contents().contains("assistant_origin_unknown"),
        "{}",
        logs.contents()
    );
}

#[tokio::test]
async fn mode_switch_same_session_and_restart_resume_stored_cursor() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    let cursor_seed = rig.cursor(SESSION_A).expect("seed cursor");
    assert_eq!(cursor_seed.last_message_id.as_deref(), Some("msg_seed"));

    // Switching to pult keeps mirroring the same bound session.
    lock_store(&rig.store)
        .set_mode(CHAT_ID, ChatMode::Pult)
        .expect("pult");
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_while_pult", Some(20), "created while pult"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("created while pult\n{SIGNATURE}")]
    );
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_while_pult")
    );

    // Switching back to bridge resumes from the stored cursor without replay.
    lock_store(&rig.store)
        .set_mode(CHAT_ID, ChatMode::Bridge)
        .expect("bridge");
    rig.control.request_recheck(CHAT_ID);
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_after_reenter", Some(30), "after reenter"),
            user_message("msg_while_pult", Some(20), "created while pult"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![
            format!("created while pult\n{SIGNATURE}"),
            format!("after reenter\n{SIGNATURE}")
        ]
    );

    // A simulated daemon restart with a fresh worker resumes the stored cursor.
    let cursor_before_restart = rig.cursor(SESSION_A).expect("cursor");
    let restarted_worker = worker(
        &rig.telegram,
        &rig.opencode,
        &rig.store,
        &[OWNER_ID],
        config(),
        MirrorControl::new(),
        test_timing(),
    );
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_after_restart", Some(40), "after restart"),
            user_message("msg_after_reenter", Some(30), "after reenter"),
            user_message("msg_while_pult", Some(20), "created while pult"),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    restarted_worker.run_cycle_for_test().await;
    assert_eq!(
        rig.telegram.sent_texts().last().map(String::as_str),
        Some(format!("after restart\n{SIGNATURE}").as_str())
    );
    assert_eq!(
        rig.cursor(SESSION_A)
            .expect("cursor")
            .last_message_id
            .as_deref(),
        Some("msg_after_restart")
    );
    assert_eq!(
        cursor_before_restart.last_message_id.as_deref(),
        Some("msg_after_reenter")
    );
}

#[tokio::test]
async fn session_switch_resets_even_with_existing_cursor_row() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_a_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    assert!(rig.cursor(SESSION_A).is_some());

    rig.opencode.put_session(available_session(SESSION_C));
    rig.opencode.set_messages(
        SESSION_C,
        json!([
            window_user("msg_c_new", 200, "newest C"),
            window_user("msg_c_old", 100, "old C")
        ]),
    );
    {
        let store = lock_store(&rig.store);
        store
            .upsert_cursor(CHAT_ID, SESSION_C, Some("msg_c_old"), Some(100))
            .expect("old cursor row");
        store
            .set_session(CHAT_ID, SESSION_C)
            .expect("switch session");
    }
    // Switch is detected even if currently in pult mode, and the old cursor
    // row is reset; entering bridge bootstraps newest without forwarding.
    lock_store(&rig.store)
        .set_mode(CHAT_ID, ChatMode::Pult)
        .expect("pult");
    rig.cycle().await;
    lock_store(&rig.store)
        .set_mode(CHAT_ID, ChatMode::Bridge)
        .expect("bridge");
    rig.control.request_recheck(CHAT_ID);
    rig.cycle().await;
    assert!(rig.telegram.sent_texts().is_empty());
    assert_eq!(
        rig.cursor(SESSION_C)
            .expect("new cursor")
            .last_message_id
            .as_deref(),
        Some("msg_c_new")
    );

    rig.opencode.set_messages(
        SESSION_C,
        json!([
            window_user("msg_c_after", 300, "after C bootstrap"),
            window_user("msg_c_new", 200, "newest C"),
            window_user("msg_c_old", 100, "old C")
        ]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("after C bootstrap\n{SIGNATURE}")]
    );
}

fn window_user(id: &str, created: i64, text: &str) -> Value {
    user_message(id, Some(created), text)
}

#[tokio::test]
async fn empty_session_bootstrap_stores_empty_marker_then_forwards_new_message() {
    let rig = MirrorRig::new().await;
    rig.opencode.set_messages(SESSION_A, json!([]));
    rig.cycle().await;
    let cursor = rig.cursor(SESSION_A).expect("empty marker");
    assert_eq!(cursor.last_message_id, None);
    assert_eq!(cursor.last_created, None);
    assert!(rig.telegram.requests().is_empty());

    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_first", Some(50), "first message")]),
    );
    rig.cycle().await;
    assert_eq!(
        rig.telegram.sent_texts(),
        vec![format!("first message\n{SIGNATURE}")]
    );
}

#[tokio::test]
async fn max_concurrent_mirrors_one_serializes_chats() {
    let telegram = MockTelegram::start().await;
    let opencode = MockOpencode::start().await;
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
    let control = MirrorControl::new();
    for (chat_id, session_id) in [(CHAT_ID, SESSION_A), (CHAT_B, SESSION_B)] {
        let store_guard = lock_store(&store);
        store_guard
            .set_mode(chat_id, ChatMode::Bridge)
            .expect("mode");
        store_guard
            .set_project(chat_id, PROJECT_NAME)
            .expect("project");
        store_guard
            .set_session(chat_id, session_id)
            .expect("session");
        store_guard
            .upsert_cursor(chat_id, session_id, Some("msg_old"), Some(100))
            .expect("cursor");
        drop(store_guard);
        opencode.put_session(available_session(session_id));
        opencode.set_messages(
            session_id,
            json!([
                user_message_with_files(
                    "msg_photo",
                    Some(200),
                    None,
                    json!([image_file("image/png", PNG_BYTES, "a.png")])
                ),
                user_message("msg_old", Some(100), "old")
            ]),
        );
    }
    let mut cfg = config();
    cfg.max_concurrent_mirrors = 1;
    let worker = MirrorWorker::with_test_timing(
        Arc::new(telegram.client()),
        Arc::new(opencode.client()),
        Arc::clone(&store),
        projects(),
        &[OWNER_ID, CHAT_B as u64],
        cfg,
        control,
        Duration::from_millis(5),
        [Duration::from_millis(5); 5],
    );
    telegram.delay_next_photo(Duration::from_millis(200));
    let started = std::time::Instant::now();
    worker.run_cycle_for_test().await;
    let elapsed = started.elapsed();
    let photos = telegram.sent_photos();
    assert_eq!(photos.len(), 2);
    let photo_requests: Vec<MockRequest> = telegram
        .requests()
        .into_iter()
        .filter(|request| request.path() == "/bottest-token/sendPhoto")
        .collect();
    assert_eq!(photo_requests.len(), 2);
    assert!(
        elapsed >= Duration::from_millis(180),
        "max=1 must serialize delayed photo sends, elapsed={elapsed:?}"
    );
    let gap = photo_requests[1]
        .received_at
        .saturating_duration_since(photo_requests[0].received_at);
    assert!(
        gap >= Duration::from_millis(140),
        "second chat photo must wait for the first delayed send, gap={gap:?}"
    );
}

#[tokio::test]
async fn worker_loop_prompts_shutdown_and_cancels_slow_requests() {
    let telegram = MockTelegram::start().await;
    let opencode = MockOpencode::start().await;
    let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
    let control = MirrorControl::new();
    {
        let store = lock_store(&store);
        store.set_mode(CHAT_ID, ChatMode::Bridge).expect("mode");
        store.set_project(CHAT_ID, PROJECT_NAME).expect("project");
        store.set_session(CHAT_ID, SESSION_A).expect("session");
        store
            .upsert_cursor(CHAT_ID, SESSION_A, Some("msg_old"), Some(100))
            .expect("cursor");
    }
    opencode.put_session(available_session(SESSION_A));
    opencode.delay_next_session_messages(SESSION_A, Duration::from_secs(5));
    opencode.set_messages(
        SESSION_A,
        json!([
            user_message("msg_new", Some(200), "slow"),
            user_message("msg_old", Some(100), "old")
        ]),
    );
    let worker = MirrorWorker::with_test_timing(
        Arc::new(telegram.client()),
        Arc::new(opencode.client()),
        Arc::clone(&store),
        projects(),
        &[OWNER_ID],
        config(),
        control,
        Duration::from_secs(60),
        [Duration::from_secs(1); 5],
    );
    let (handle, signal) = shutdown_channel();
    let task = tokio::spawn(async move { worker.run(signal).await });
    wait_for(Duration::from_secs(2), || {
        opencode
            .requests_matching("GET", |path| path == "/api/session/ses_mirror_a/message")
            .len()
            == 1
    })
    .await;
    let started = std::time::Instant::now();
    handle.trigger();
    tokio::time::timeout(Duration::from_millis(500), task)
        .await
        .expect("mirror worker stops promptly")
        .expect("join mirror worker");
    assert!(
        started.elapsed() < Duration::from_millis(500),
        "shutdown must cancel slow mirror request promptly"
    );
}

#[tokio::test]
async fn logs_db_outbox_and_debug_never_leak_mirror_content_or_payloads() {
    let rig = MirrorRig::new().await;
    let logs = LogCapture::start();
    rig.opencode.set_messages(
        SESSION_A,
        json!([user_message("msg_seed", Some(10), "seed")]),
    );
    rig.cycle().await;
    let secret_text = "TOP_SECRET_MIRROR_TEXT";
    let secret_assistant = "TOP_SECRET_ASSISTANT_TEXT";
    let secret_name = "secret-file-name.png";
    let secret_path = PROJECT_DIR;
    rig.opencode.set_messages(
        SESSION_A,
        json!([
            assistant_message("msg_secret_a", 300, secret_assistant),
            user_message_with_files(
                "msg_secret",
                Some(200),
                Some(secret_text),
                json!([
                    image_file("image/png", PNG_BYTES, secret_name),
                    { "data": "SECRET_BASE64_GARBAGE!!!", "mime": "image/jpeg" },
                    {
                        "data": STANDARD.encode(PNG_BYTES),
                        "mime": "image/jpeg"
                    }
                ])
            ),
            user_message("msg_seed", Some(10), "seed")
        ]),
    );
    rig.cycle().await;
    let captured = logs.contents();
    let encoded = STANDARD.encode(PNG_BYTES);
    for secret in [
        secret_text,
        secret_assistant,
        secret_name,
        encoded.as_str(),
        SIGNATURE,
        ASSISTANT_SIGNATURE,
        TEST_TELEGRAM_TOKEN,
        secret_path,
        "MIRROR-PNG-DATA",
    ] {
        assert!(
            !captured.contains(secret),
            "logs leaked {secret}: {captured}"
        );
    }
    assert!(
        captured.contains("reverse mirror message delivered"),
        "{captured}"
    );
    assert!(captured.contains("magic_mismatch"), "{captured}");
    assert!(captured.contains("malformed_base64"), "{captured}");

    let store = lock_store(&rig.store);
    assert!(store.list_outbox().expect("outbox").is_empty());
    assert!(store.list_all().expect("inbox").is_empty());
    assert_eq!(store.outbox_counts().expect("counts").pending, 0);
    let cursor = store
        .get_cursor(CHAT_ID, SESSION_A)
        .expect("cursor")
        .expect("row");
    assert_eq!(cursor.last_message_id.as_deref(), Some("msg_secret_a"));
    assert_eq!(cursor.last_created, Some(300));
    drop(store);

    let image = MirrorImage {
        mime: ghost_link_core::ImageMime::Png,
        bytes: PNG_BYTES.to_vec(),
    };
    let image_debug = format!("{image:?}");
    assert!(!image_debug.contains(encoded.as_str()), "{image_debug}");
    assert!(!image_debug.contains("MIRROR-PNG-DATA"), "{image_debug}");
    let message_debug = format!(
        "{:?}",
        parse_message(user_message_with_files(
            "msg_secret",
            Some(200),
            Some(secret_text),
            json!([image_file("image/png", PNG_BYTES, secret_name)])
        ))
    );
    for secret in [secret_text, secret_name, encoded.as_str()] {
        assert!(
            !message_debug.contains(secret),
            "message Debug leaked {secret}: {message_debug}"
        );
    }
    let assistant_debug = format!(
        "{:?}",
        parse_message(assistant_message("msg_secret_a", 300, secret_assistant))
    );
    assert!(
        !assistant_debug.contains(secret_assistant),
        "assistant Debug leaked: {assistant_debug}"
    );
}

#[test]
fn text_chunk_max_constant_matches_format_budget() {
    assert_eq!(MIRROR_MAX_TEXT_UTF16_UNITS, 4000);
    assert_eq!(
        MIRROR_MAX_TEXT_UTF16_UNITS,
        crate::format::TELEGRAM_SAFE_MESSAGE_UTF16_UNITS
    );
}

#[test]
fn mirror_image_debug_redacts_bytes() {
    let image = MirrorImage {
        mime: ghost_link_core::ImageMime::Jpeg,
        bytes: JPEG_BYTES.to_vec(),
    };
    let debug = format!("{image:?}");
    assert!(!debug.contains("MIRROR-JPEG-DATA"), "{debug}");
    assert!(!debug.contains(&STANDARD.encode(JPEG_BYTES)), "{debug}");
}
