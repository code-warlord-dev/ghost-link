//! Bounded full-session TUI/GUI↔Telegram mirror worker (ADR-0008).
//!
//! The worker polls bound trusted sessions in both `pult` and `bridge` modes
//! for new `type=user` and finalized `type=assistant` messages. User messages
//! mirror text and bounded inline images (JPEG/PNG/WebP, maximum 4 images,
//! maximum 10 MiB decoded each, MIME plus magic validated); assistant messages
//! mirror only finalized visible text (never streaming partials, reasoning,
//! or tool parts) with a distinct assistant signature. Telegram-originated
//! user echoes and the assistant entries belonging to their runs are skipped
//! so final answers are delivered once through the durable outbox. Delivery is
//! direct best-effort and not durable: only safe cursor metadata is persisted,
//! and retries happen only in memory with bounded backoff. Message pagination
//! and origin lookup are bounded per polling cycle. Logs carry static
//! identifiers, counts, reasons, error kinds, and HTTP statuses only; message
//! text, captions, filenames, base64 payloads, bytes, paths, and full
//! signatures are never logged or stored.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ghost_link_core::{ImageMime, MAX_IMAGE_ATTACHMENT_BYTES, is_valid_session_id};
use ghost_link_opencode::{
    MAX_SESSION_MESSAGE_LIMIT, OpencodeClient, OpencodeError, Session, SessionFile, SessionMessage,
    SessionMessageOrder,
};
use ghost_link_store::{BridgeCursor, ChatMode, Store, StoreError};
use ghost_link_tg::{TelegramClient, TelegramError};
use tokio::sync::{Notify, Semaphore};
use tokio::task::JoinSet;

use crate::config::BridgeConfig;
use crate::dialogue::{MirrorState, TELEGRAM_ORIGIN_MARKER, lock_store};
use crate::format::{escape_html_text, utf16_len};
use crate::lifecycle::ShutdownSignal;

/// Maximum UTF-16 code units in one mirrored text message (Telegram safety budget).
pub const MIRROR_MAX_TEXT_UTF16_UNITS: usize = 4000;
/// Safe caption UTF-16 budget used before falling back to text-only chunks.
pub const MIRROR_MAX_CAPTION_UTF16_UNITS: usize = 1000;
/// Maximum valid images delivered from one mirrored message.
pub const MIRROR_MAX_IMAGES: usize = 4;
/// Maximum encoded base64 length for one 10 MiB image payload.
pub const MIRROR_MAX_IMAGE_BASE64_BYTES: usize = 13_981_016;
/// Maximum number of allowlisted chats tracked in mirror runtime state.
pub const MAX_MIRROR_TRACKED_CHATS: usize = 256;
/// Maximum page size requested from OpenCode message pagination (API max 200).
pub const MIRROR_MESSAGE_PAGE_LIMIT: u32 = MAX_SESSION_MESSAGE_LIMIT;
/// Maximum newest→older message pages fetched in one polling cycle.
pub const MIRROR_MAX_MESSAGE_PAGES: usize = 4;
/// Maximum older origin-lookup pages fetched in one cycle to resolve origin
/// by following the same unfiltered cursor chain as the first message page.
pub const MIRROR_MAX_ORIGIN_LOOKUP_PAGES: usize = 4;
/// Static content-free notice sent once when a bound session becomes unavailable.
pub const MIRROR_PAUSED_NOTICE: &str = "Reverse mirror paused: bound session unavailable. Use /resume, /new, or /mode to resume mirroring.";
/// Legacy bridge Telegram-origin prefix checked at the start of trimmed text.
pub const LEGACY_TELEGRAM_ORIGIN_PREFIX: &str = "Отправлено из Telegram:";

const MIRROR_BACKOFF_SECS: [u64; 5] = [1, 2, 4, 8, 15];

/// Bounded reverse-mirror error backoff: 1, 2, 4, 8, 15 s capped at 15 s.
pub fn mirror_backoff(attempt: u32) -> Duration {
    Duration::from_secs(MIRROR_BACKOFF_SECS[usize::try_from(attempt).unwrap_or(usize::MAX).min(4)])
}

/// Builds the HTML italic user reverse-mirror signature for the configured label.
pub fn signature_html(instance_label: &str) -> String {
    format!(
        "<i>└─ Отправлено с {}.OpenCode.TUI</i>",
        escape_html_text(instance_label)
    )
}

/// Builds the HTML italic assistant mirror signature for the configured label.
pub fn assistant_signature_html(instance_label: &str) -> String {
    format!(
        "<i>└─ Ответ из {}.OpenCode.TUI</i>",
        escape_html_text(instance_label)
    )
}

fn escaped_char_weight(character: char) -> usize {
    match character {
        '&' => 5,
        '<' | '>' => 4,
        _ => character.len_utf16(),
    }
}

fn split_raw_text_by_escaped_budget(text: &str, max_utf16: usize) -> Vec<String> {
    let budget = max_utf16.max(1);
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut current_weight = 0usize;
    for character in text.chars() {
        let weight = escaped_char_weight(character);
        if !current.is_empty() && current_weight.saturating_add(weight) > budget {
            chunks.push(std::mem::take(&mut current));
            current_weight = 0;
        }
        current.push(character);
        current_weight = current_weight.saturating_add(weight);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn build_text_chunks_with_signature(text: &str, signature: &str) -> Vec<String> {
    if text.trim().is_empty() {
        return Vec::new();
    }
    let suffix = format!("\n{signature}");
    let suffix_units = utf16_len(&suffix);
    let mut raw_chunks = split_raw_text_by_escaped_budget(text, MIRROR_MAX_TEXT_UTF16_UNITS);
    if raw_chunks.is_empty() {
        return Vec::new();
    }
    let last_budget = MIRROR_MAX_TEXT_UTF16_UNITS
        .saturating_sub(suffix_units)
        .max(1);
    let escaped_last_units = utf16_len(&escape_html_text(
        raw_chunks.last().map(String::as_str).unwrap_or_default(),
    ));
    if escaped_last_units > last_budget {
        let last = raw_chunks.pop().unwrap_or_default();
        raw_chunks.extend(split_raw_text_by_escaped_budget(&last, last_budget));
    }
    let mut out: Vec<String> = raw_chunks
        .into_iter()
        .map(|chunk| escape_html_text(&chunk))
        .collect();
    if let Some(last) = out.last_mut() {
        last.push_str(&suffix);
    }
    out
}

/// Builds HTML text chunks for a mirrored user message, with the user
/// signature appended only to the final chunk and no chunk exceeding 4000
/// UTF-16 units.
///
/// The text is HTML-escaped per chunk so entities are never split; splitting
/// happens at Rust `char` boundaries, so UTF-16 surrogate pairs are never cut.
/// Whitespace-only text produces no chunks.
pub fn build_text_chunks(text: &str, instance_label: &str) -> Vec<String> {
    build_text_chunks_with_signature(text, &signature_html(instance_label))
}

/// Builds HTML text chunks for a mirrored finalized assistant message, with
/// the distinct assistant signature appended only to the final chunk.
pub fn build_assistant_text_chunks(text: &str, instance_label: &str) -> Vec<String> {
    build_text_chunks_with_signature(text, &assistant_signature_html(instance_label))
}

/// Deterministic skip reason for an inline image candidate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageSkipReason {
    /// Source descriptor is present but not inline.
    NonInline,
    /// MIME field is missing.
    MissingMime,
    /// MIME is not JPEG, PNG, or WebP.
    UnsupportedMime,
    /// Base64 data is missing or empty.
    MissingData,
    /// Encoded base64 length exceeds the 10 MiB decoded cap.
    EncodedTooLarge,
    /// Base64 data is invalid or malformed.
    MalformedBase64,
    /// Decoded payload is empty.
    EmptyDecoded,
    /// Decoded payload exceeds 10 MiB.
    DecodedTooLarge,
    /// Magic bytes do not match the declared MIME type.
    MagicMismatch,
    /// More than four valid images were supplied in one message.
    TooManyImages,
}

impl ImageSkipReason {
    /// Static safe log reason.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NonInline => "non_inline",
            Self::MissingMime => "missing_mime",
            Self::UnsupportedMime => "unsupported_mime",
            Self::MissingData => "missing_data",
            Self::EncodedTooLarge => "encoded_too_large",
            Self::MalformedBase64 => "malformed_base64",
            Self::EmptyDecoded => "empty_decoded",
            Self::DecodedTooLarge => "decoded_too_large",
            Self::MagicMismatch => "magic_mismatch",
            Self::TooManyImages => "too_many_images",
        }
    }
}

/// One validated transient mirror image. Debug never renders bytes.
#[derive(Clone)]
pub(crate) struct MirrorImage {
    pub(crate) mime: ImageMime,
    pub(crate) bytes: Vec<u8>,
}

impl std::fmt::Debug for MirrorImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MirrorImage")
            .field("mime", &self.mime)
            .field("bytes_len", &self.bytes.len())
            .finish()
    }
}

/// Result of validating every file attachment of one user message before send.
#[derive(Default)]
pub(crate) struct ImageValidation {
    pub(crate) images: Vec<MirrorImage>,
    pub(crate) skipped: BTreeMap<&'static str, usize>,
}

impl ImageValidation {
    fn skip(&mut self, reason: ImageSkipReason) {
        *self.skipped.entry(reason.as_str()).or_insert(0) += 1;
    }
}

fn file_is_inline(file: &SessionFile) -> bool {
    let Some(source) = &file.source else {
        return true;
    };
    source
        .as_object()
        .and_then(|object| object.get("type"))
        .and_then(serde_json::Value::as_str)
        .is_some_and(|kind| kind.eq_ignore_ascii_case("inline"))
}

/// Validates all file entries without decoding more than needed and without
/// any network call. Valid images are retained in order, at most four.
pub(crate) fn validate_mirror_images(files: &[SessionFile]) -> ImageValidation {
    let mut result = ImageValidation::default();
    for file in files {
        if !file_is_inline(file) {
            result.skip(ImageSkipReason::NonInline);
            continue;
        }
        let Some(declared_mime) = file.mime.as_deref() else {
            result.skip(ImageSkipReason::MissingMime);
            continue;
        };
        let Some(mime) = ImageMime::parse(declared_mime) else {
            result.skip(ImageSkipReason::UnsupportedMime);
            continue;
        };
        if file.data.is_empty() {
            result.skip(ImageSkipReason::MissingData);
            continue;
        }
        if file.data.len() > MIRROR_MAX_IMAGE_BASE64_BYTES {
            result.skip(ImageSkipReason::EncodedTooLarge);
            continue;
        }
        if result.images.len() >= MIRROR_MAX_IMAGES {
            result.skip(ImageSkipReason::TooManyImages);
            continue;
        }
        let Ok(decoded) = STANDARD.decode(file.data.as_bytes()) else {
            result.skip(ImageSkipReason::MalformedBase64);
            continue;
        };
        if decoded.is_empty() {
            result.skip(ImageSkipReason::EmptyDecoded);
            continue;
        }
        if u64::try_from(decoded.len()).unwrap_or(u64::MAX) > MAX_IMAGE_ATTACHMENT_BYTES {
            result.skip(ImageSkipReason::DecodedTooLarge);
            continue;
        }
        if !mime.matches_magic(&decoded) {
            result.skip(ImageSkipReason::MagicMismatch);
            continue;
        }
        result.images.push(MirrorImage {
            mime,
            bytes: decoded,
        });
    }
    result
}

fn is_legacy_telegram_prompt_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("msg_tg_") else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_daemon_prompt_id(id: &str) -> bool {
    let Some(rest) = id.strip_prefix("msg_") else {
        return false;
    };
    rest.len() == 32
        && rest
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Returns a static reason when a user message is a Telegram-originated echo.
pub(crate) fn telegram_origin_skip_reason(message: &SessionMessage) -> Option<&'static str> {
    if is_legacy_telegram_prompt_id(&message.id) {
        return Some("echo_legacy_id");
    }
    if is_daemon_prompt_id(&message.id) {
        return Some("echo_daemon_id");
    }
    if let Some(text) = message.text.as_deref() {
        if text.contains(TELEGRAM_ORIGIN_MARKER) {
            return Some("echo_marker");
        }
        if text.trim_start().starts_with(LEGACY_TELEGRAM_ORIGIN_PREFIX) {
            return Some("echo_legacy_prefix");
        }
    }
    None
}

fn message_created(message: &SessionMessage) -> Option<i64> {
    message
        .time
        .and_then(|time| time.created)
        .filter(|created| *created >= 0)
}

fn is_valid_cursor_message_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 255
        && !value
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

fn is_mirrorable_message(message: &SessionMessage) -> bool {
    matches!(message.kind.as_str(), "user" | "assistant")
}

/// Sorts all mirrorable `user`/`assistant` messages oldest→newest
/// deterministically.
///
/// OpenCode returns messages newest-first. Messages with equal or missing
/// timestamps preserve that reversed input order so older entries come first.
#[allow(dead_code)]
pub(crate) fn sorted_user_messages(messages: &[SessionMessage]) -> Vec<&SessionMessage> {
    sorted_mirror_messages(messages)
}

/// Sorts all mirrorable `user`/`assistant` messages oldest→newest.
pub(crate) fn sorted_mirror_messages(messages: &[SessionMessage]) -> Vec<&SessionMessage> {
    let mut indexed: Vec<(usize, &SessionMessage)> = messages
        .iter()
        .enumerate()
        .filter(|(_, message)| is_mirrorable_message(message))
        .collect();
    indexed.sort_by(|(index_a, a), (index_b, b)| {
        message_created(a)
            .cmp(&message_created(b))
            .then_with(|| index_b.cmp(index_a))
    });
    indexed.into_iter().map(|(_, message)| message).collect()
}

/// Selects pending mirrorable messages strictly after the stored cursor.
///
/// If `last_message_id` is present in the current list, only messages after it
/// are returned. Otherwise a stored `last_created` is used as a strict
/// `created > last_created` fallback when present. An empty marker (both
/// fields absent) selects all sorted mirrorable messages. When an ID is absent
/// from the list and no timestamp is available, no message is selected rather
/// than replaying history.
pub(crate) fn select_pending_mirror_messages<'a>(
    messages: &'a [SessionMessage],
    cursor: &BridgeCursor,
) -> Vec<&'a SessionMessage> {
    let sorted = sorted_mirror_messages(messages);
    if let Some(last_id) = cursor.last_message_id.as_deref() {
        if let Some(position) = sorted.iter().position(|message| message.id == last_id) {
            return sorted.into_iter().skip(position + 1).collect();
        }
        let Some(last_created) = cursor.last_created else {
            return Vec::new();
        };
        return sorted
            .into_iter()
            .filter(|message| {
                message_created(message).is_some_and(|created| created > last_created)
            })
            .collect();
    }
    if let Some(last_created) = cursor.last_created {
        return sorted
            .into_iter()
            .filter(|message| {
                message_created(message).is_some_and(|created| created > last_created)
            })
            .collect();
    }
    sorted
}

#[allow(dead_code)]
pub(crate) fn select_pending_user_messages<'a>(
    messages: &'a [SessionMessage],
    cursor: &BridgeCursor,
) -> Vec<&'a SessionMessage> {
    select_pending_mirror_messages(messages, cursor)
}

/// Computes the cursor to store for a fresh bootstrap (newest mirrorable
/// user/assistant message or empty marker). Returns `None` when mirrorable
/// messages exist but the newest one has no safely storable ID or timestamp.
pub(crate) fn bootstrap_cursor(
    messages: &[SessionMessage],
) -> Option<(Option<String>, Option<i64>)> {
    let sorted = sorted_mirror_messages(messages);
    let Some(newest) = sorted.last() else {
        return Some((None, None));
    };
    let id = is_valid_cursor_message_id(&newest.id).then(|| newest.id.clone());
    let created = message_created(newest);
    if id.is_none() && created.is_none() {
        None
    } else {
        Some((id, created))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AssistantOrigin {
    Tui,
    Telegram(&'static str),
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OriginResolution {
    Origin(AssistantOrigin),
    Unknown,
    Paused,
}

#[derive(Clone, Copy, Debug)]
enum OriginNodeKind {
    User(Option<&'static str>),
    Assistant,
}

#[derive(Debug)]
struct OriginNode {
    id: String,
    kind: OriginNodeKind,
    created: Option<i64>,
}

fn origin_node(message: &SessionMessage) -> OriginNode {
    let kind = if message.kind == "assistant" {
        OriginNodeKind::Assistant
    } else {
        OriginNodeKind::User(telegram_origin_skip_reason(message))
    };
    OriginNode {
        id: message.id.clone(),
        kind,
        created: message_created(message),
    }
}

fn collect_origin_nodes(messages: &[SessionMessage]) -> Vec<OriginNode> {
    messages
        .iter()
        .filter(|message| is_mirrorable_message(message))
        .map(origin_node)
        .collect()
}

/// Resolves the nearest preceding user origin for `assistant_id` from the
/// currently loaded ordered context. Returns `None` only when the assistant is
/// present but no preceding user is loaded (caller may page older history).
fn resolve_origin_in_nodes(nodes: &[OriginNode], assistant_id: &str) -> Option<AssistantOrigin> {
    let mut indexed: Vec<(usize, &OriginNode)> = nodes.iter().enumerate().collect();
    indexed.sort_by(|(index_a, a), (index_b, b)| {
        a.created.cmp(&b.created).then_with(|| index_b.cmp(index_a))
    });
    let Some(position) = indexed.iter().position(|(_, node)| {
        node.id == assistant_id && matches!(node.kind, OriginNodeKind::Assistant)
    }) else {
        return Some(AssistantOrigin::Unknown);
    };
    for (_, node) in indexed[..position].iter().rev() {
        if let OriginNodeKind::User(reason) = node.kind {
            return Some(match reason {
                Some(reason) => AssistantOrigin::Telegram(reason),
                None => AssistantOrigin::Tui,
            });
        }
    }
    None
}

fn can_advance_cursor(message: &SessionMessage) -> bool {
    is_valid_cursor_message_id(&message.id) || message_created(message).is_some()
}

fn advanced_cursor(
    message: &SessionMessage,
    previous_created: Option<i64>,
) -> (Option<String>, Option<i64>) {
    let id = is_valid_cursor_message_id(&message.id).then(|| message.id.clone());
    let created = message_created(message).or(previous_created);
    (id, created)
}

/// Shared live reverse-mirror status and explicit resume/recheck control.
#[derive(Clone, Default)]
pub struct MirrorControl {
    inner: Arc<MirrorControlInner>,
}

#[derive(Default)]
struct MirrorControlInner {
    state: Mutex<MirrorControlState>,
    notify: Notify,
}

#[derive(Default)]
struct MirrorControlState {
    paused: BTreeMap<i64, String>,
    recheck_generation: BTreeMap<i64, u64>,
}

impl MirrorControl {
    /// Creates empty shared mirror state (disabled until a session is bound).
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, MirrorControlState> {
        self.inner
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn prune_bounded_map(map: &mut BTreeMap<i64, String>) {
        while map.len() >= MAX_MIRROR_TRACKED_CHATS {
            let Some(key) = map.keys().next().copied() else {
                break;
            };
            map.remove(&key);
        }
    }

    fn prune_bounded_generations(map: &mut BTreeMap<i64, u64>) {
        while map.len() >= MAX_MIRROR_TRACKED_CHATS {
            let Some(key) = map.keys().next().copied() else {
                break;
            };
            map.remove(&key);
        }
    }

    /// Marks `(chat_id, session_id)` paused. Returns `true` only for a new
    /// pause event (different or previously unpaused session).
    pub(crate) fn mark_paused(&self, chat_id: i64, session_id: &str) -> bool {
        let mut state = self.lock();
        if state.paused.get(&chat_id).map(String::as_str) == Some(session_id) {
            return false;
        }
        if !state.paused.contains_key(&chat_id) {
            Self::prune_bounded_map(&mut state.paused);
        }
        state.paused.insert(chat_id, session_id.to_owned());
        true
    }

    pub(crate) fn is_paused(&self, chat_id: i64, session_id: &str) -> bool {
        self.lock().paused.get(&chat_id).map(String::as_str) == Some(session_id)
    }

    /// Clears a pause and requests an immediate worker recheck for `chat_id`.
    pub fn request_recheck(&self, chat_id: i64) {
        {
            let mut state = self.lock();
            state.paused.remove(&chat_id);
            if !state.recheck_generation.contains_key(&chat_id) {
                Self::prune_bounded_generations(&mut state.recheck_generation);
            }
            let entry = state.recheck_generation.entry(chat_id).or_insert(0);
            *entry = entry.saturating_add(1);
        }
        self.inner.notify.notify_one();
    }

    fn generation(&self, chat_id: i64) -> u64 {
        self.lock()
            .recheck_generation
            .get(&chat_id)
            .copied()
            .unwrap_or(0)
    }

    /// Live mirror state for `/status` and `/help`.
    ///
    /// Mirroring is active for any bound session in both `pult` and `bridge`
    /// modes; only an unbound chat is disabled.
    pub fn state_for(
        &self,
        chat_id: i64,
        _mode: ChatMode,
        session_id: Option<&str>,
    ) -> MirrorState {
        let Some(session_id) = session_id else {
            return MirrorState::Disabled;
        };
        if self.is_paused(chat_id, session_id) {
            MirrorState::Paused
        } else {
            MirrorState::Active
        }
    }

    async fn notified(&self) {
        self.inner.notify.notified().await;
    }
}

#[derive(Default)]
struct WorkerRuntime {
    chats: BTreeMap<i64, ChatRuntime>,
}

struct ChatRuntime {
    initialized: bool,
    known_session: Option<String>,
    backoff_attempt: u32,
    next_attempt: Instant,
    seen_recheck_generation: u64,
}

impl ChatRuntime {
    fn new(now: Instant, generation: u64) -> Self {
        Self {
            initialized: false,
            known_session: None,
            backoff_attempt: 0,
            next_attempt: now,
            seen_recheck_generation: generation,
        }
    }
}

/// Bounded reverse-mirror worker shared by the daemon composition root.
#[derive(Clone)]
pub struct MirrorWorker {
    inner: Arc<MirrorWorkerInner>,
}

struct MirrorWorkerInner {
    telegram: Arc<TelegramClient>,
    opencode: Arc<OpencodeClient>,
    store: Arc<Mutex<Store>>,
    projects: BTreeMap<String, PathBuf>,
    allowed_chats: Vec<i64>,
    config: BridgeConfig,
    control: MirrorControl,
    semaphore: Arc<Semaphore>,
    runtime: Mutex<WorkerRuntime>,
    poll_interval: Duration,
    backoff_delays: [Duration; 5],
}

impl MirrorWorker {
    /// Creates the production mirror worker with validated `[bridge]` settings.
    pub fn new(
        telegram: Arc<TelegramClient>,
        opencode: Arc<OpencodeClient>,
        store: Arc<Mutex<Store>>,
        projects: BTreeMap<String, PathBuf>,
        allowed_user_ids: &[u64],
        config: BridgeConfig,
        control: MirrorControl,
    ) -> Self {
        let poll_interval = Duration::from_millis(config.mirror_poll_ms.max(1));
        let backoff_delays = [0, 1, 2, 3, 4].map(mirror_backoff);
        Self::build(
            telegram,
            opencode,
            store,
            projects,
            allowed_user_ids,
            config,
            control,
            poll_interval,
            backoff_delays,
        )
    }

    #[cfg(test)]
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn with_test_timing(
        telegram: Arc<TelegramClient>,
        opencode: Arc<OpencodeClient>,
        store: Arc<Mutex<Store>>,
        projects: BTreeMap<String, PathBuf>,
        allowed_user_ids: &[u64],
        config: BridgeConfig,
        control: MirrorControl,
        poll_interval: Duration,
        backoff_delays: [Duration; 5],
    ) -> Self {
        Self::build(
            telegram,
            opencode,
            store,
            projects,
            allowed_user_ids,
            config,
            control,
            poll_interval,
            backoff_delays,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn build(
        telegram: Arc<TelegramClient>,
        opencode: Arc<OpencodeClient>,
        store: Arc<Mutex<Store>>,
        projects: BTreeMap<String, PathBuf>,
        allowed_user_ids: &[u64],
        config: BridgeConfig,
        control: MirrorControl,
        poll_interval: Duration,
        backoff_delays: [Duration; 5],
    ) -> Self {
        let mut allowed_chats: Vec<i64> = allowed_user_ids
            .iter()
            .filter_map(|id| i64::try_from(*id).ok())
            .filter(|id| *id > 0)
            .collect();
        allowed_chats.sort_unstable();
        allowed_chats.dedup();
        allowed_chats.truncate(MAX_MIRROR_TRACKED_CHATS);
        let permits = usize::try_from(config.max_concurrent_mirrors.max(1))
            .unwrap_or(usize::MAX)
            .min(i32::MAX as usize);
        Self {
            inner: Arc::new(MirrorWorkerInner {
                telegram,
                opencode,
                store,
                projects,
                allowed_chats,
                config,
                control,
                semaphore: Arc::new(Semaphore::new(permits)),
                runtime: Mutex::new(WorkerRuntime::default()),
                poll_interval,
                backoff_delays,
            }),
        }
    }

    fn label(&self) -> &str {
        &self.inner.config.instance_label
    }

    fn runtime(&self) -> MutexGuard<'_, WorkerRuntime> {
        self.inner
            .runtime
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    fn apply_success(&self, chat_id: i64) {
        let mut runtime = self.runtime();
        if let Some(state) = runtime.chats.get_mut(&chat_id) {
            state.backoff_attempt = 0;
            state.next_attempt = Instant::now();
        }
    }

    fn apply_failure(&self, chat_id: i64) -> Duration {
        let delay;
        let attempt;
        {
            let mut runtime = self.runtime();
            let now = Instant::now();
            let state = runtime
                .chats
                .entry(chat_id)
                .or_insert_with(|| ChatRuntime::new(now, 0));
            attempt = state.backoff_attempt;
            let configured = usize::try_from(attempt)
                .unwrap_or(usize::MAX)
                .min(self.inner.backoff_delays.len() - 1);
            delay = self.inner.backoff_delays[configured];
            state.backoff_attempt = attempt.saturating_add(1);
            state.next_attempt = now + delay;
        }
        tracing::info!(
            chat_id,
            attempt,
            backoff_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
            "reverse mirror backing off"
        );
        delay
    }

    /// Runs the polling loop until shutdown, cancelling pending tasks promptly.
    pub async fn run(&self, mut shutdown: ShutdownSignal) {
        tracing::info!(
            poll_ms = u64::try_from(self.inner.poll_interval.as_millis()).unwrap_or(u64::MAX),
            max_concurrent = self.inner.config.max_concurrent_mirrors,
            "reverse mirror worker started"
        );
        loop {
            if shutdown.is_requested() {
                break;
            }
            if self.run_cycle(Some(&mut shutdown)).await {
                break;
            }
            tokio::select! {
                () = shutdown.requested() => break,
                () = self.inner.control.notified() => {}
                () = tokio::time::sleep(self.inner.poll_interval) => {}
            }
        }
        tracing::info!("reverse mirror worker stopped");
    }

    #[cfg(test)]
    pub(crate) async fn run_cycle_for_test(&self) {
        let _ = self.run_cycle(None).await;
    }

    /// Executes one bounded poll cycle; returns `true` when shutdown aborted it.
    async fn run_cycle(&self, mut shutdown: Option<&mut ShutdownSignal>) -> bool {
        let now = Instant::now();
        let mut candidates: Vec<(i64, String)> = Vec::new();
        for chat_id in self.inner.allowed_chats.clone() {
            let snapshot = {
                let store = lock_store(&self.inner.store);
                (|| -> Result<(ChatMode, Option<String>), StoreError> {
                    Ok((store.get_mode(chat_id)?, store.get_session(chat_id)?))
                })()
            };
            let (_mode, session) = match snapshot {
                Ok(snapshot) => snapshot,
                Err(_) => {
                    tracing::warn!(
                        chat_id,
                        error_kind = "store",
                        "reverse mirror state lookup failed"
                    );
                    self.apply_failure(chat_id);
                    continue;
                }
            };
            let generation = self.inner.control.generation(chat_id);
            let mut session_changed_to: Option<String> = None;
            let mut offer_candidate = false;
            {
                let mut runtime = self.runtime();
                let state = runtime
                    .chats
                    .entry(chat_id)
                    .or_insert_with(|| ChatRuntime::new(now, generation));
                if state.seen_recheck_generation != generation {
                    state.seen_recheck_generation = generation;
                    state.backoff_attempt = 0;
                    state.next_attempt = now;
                }
                if !state.initialized {
                    state.initialized = true;
                    state.known_session = session.clone();
                } else if let Some(new_session) = session.as_ref()
                    && state.known_session.as_deref() != Some(new_session.as_str())
                {
                    state.known_session = Some(new_session.clone());
                    state.backoff_attempt = 0;
                    state.next_attempt = now;
                    session_changed_to = Some(new_session.clone());
                }
                if session.is_none() {
                    state.backoff_attempt = 0;
                    state.next_attempt = now;
                } else if let Some(session_id) = session.as_deref() {
                    let paused = self.inner.control.is_paused(chat_id, session_id);
                    if !paused && now >= state.next_attempt {
                        offer_candidate = true;
                    }
                }
            }
            if let Some(new_session) = session_changed_to
                && is_valid_session_id(&new_session)
            {
                let delete = {
                    let store = lock_store(&self.inner.store);
                    store.delete_cursor(chat_id, &new_session)
                };
                if delete.is_err() {
                    tracing::warn!(
                        chat_id,
                        error_kind = "store",
                        "reverse mirror failed to reset cursor for changed session"
                    );
                    self.apply_failure(chat_id);
                    offer_candidate = false;
                }
            }
            if offer_candidate && let Some(session_id) = session {
                candidates.push((chat_id, session_id));
            }
        }

        if candidates.is_empty() {
            return false;
        }
        let mut join_set = JoinSet::new();
        for (chat_id, session_id) in candidates {
            let worker = self.clone();
            join_set.spawn(async move {
                let result = worker.process_chat(chat_id, session_id).await;
                (chat_id, result)
            });
        }
        loop {
            let joined = if let Some(signal) = shutdown.as_deref_mut() {
                tokio::select! {
                    () = signal.requested() => {
                        join_set.abort_all();
                        while join_set.join_next().await.is_some() {}
                        return true;
                    }
                    joined = join_set.join_next() => joined,
                }
            } else {
                join_set.join_next().await
            };
            match joined {
                None => break,
                Some(Ok((chat_id, Ok(())))) => self.apply_success(chat_id),
                Some(Ok((chat_id, Err(())))) => {
                    self.apply_failure(chat_id);
                }
                Some(Err(_)) => {
                    tracing::warn!("reverse mirror task failed unexpectedly");
                }
            }
        }
        false
    }

    async fn process_chat(&self, chat_id: i64, session_id: String) -> Result<(), ()> {
        let inner = &self.inner;
        let Ok(_permit) = inner.semaphore.clone().acquire_owned().await else {
            return Err(());
        };
        let snapshot = {
            let store = lock_store(&inner.store);
            (|| -> Result<(ChatMode, Option<String>), StoreError> {
                Ok((store.get_mode(chat_id)?, store.get_session(chat_id)?))
            })()
        };
        let (_mode, current_session) = match snapshot {
            Ok(snapshot) => snapshot,
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    error_kind = "store",
                    "reverse mirror state lookup failed"
                );
                return Err(());
            }
        };
        if current_session.as_deref() != Some(session_id.as_str())
            || inner.control.is_paused(chat_id, &session_id)
        {
            return Ok(());
        }
        let project_path = match self.project_path(chat_id) {
            Ok(Some(path)) => path,
            Ok(None) => {
                self.pause_unavailable(chat_id, &session_id, "project_unavailable")
                    .await;
                return Ok(());
            }
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    error_kind = "store",
                    "reverse mirror project lookup failed"
                );
                return Err(());
            }
        };
        if !is_valid_session_id(&session_id) {
            self.pause_unavailable(chat_id, &session_id, "invalid_session")
                .await;
            return Ok(());
        }
        match inner.opencode.get_session(&session_id).await {
            Ok(session) => {
                if session.is_archived() {
                    self.pause_unavailable(chat_id, &session_id, "archived")
                        .await;
                    return Ok(());
                }
                if !session_location_matches_project(&session, &project_path) {
                    self.pause_unavailable(chat_id, &session_id, "location_mismatch")
                        .await;
                    return Ok(());
                }
            }
            Err(OpencodeError::Api { status: 404, .. }) => {
                self.pause_unavailable(chat_id, &session_id, "session_not_found")
                    .await;
                return Ok(());
            }
            Err(error) => {
                log_opencode_failure(chat_id, &session_id, "session_check_failed", &error);
                return Err(());
            }
        }
        let cursor = {
            let store = lock_store(&inner.store);
            match store.get_cursor(chat_id, &session_id) {
                Ok(cursor) => cursor,
                Err(_) => {
                    tracing::warn!(
                        chat_id,
                        session_id = %session_id,
                        "reverse mirror cursor unreadable; bootstrapping newest"
                    );
                    None
                }
            }
        };
        let mut messages: Vec<SessionMessage> = Vec::new();
        let mut next_cursor: Option<String> = None;
        let mut request_cursor: Option<String> = None;
        let mut pages_fetched = 0usize;
        loop {
            if pages_fetched >= MIRROR_MAX_MESSAGE_PAGES {
                break;
            }
            let page = match inner
                .opencode
                .session_messages_page(
                    &session_id,
                    MIRROR_MESSAGE_PAGE_LIMIT,
                    SessionMessageOrder::Desc,
                    None,
                    request_cursor.as_deref(),
                )
                .await
            {
                Ok(page) => page,
                Err(OpencodeError::Api { status: 404, .. }) => {
                    self.pause_unavailable(chat_id, &session_id, "session_not_found")
                        .await;
                    return Ok(());
                }
                Err(error) => {
                    log_opencode_failure(chat_id, &session_id, "messages_fetch_failed", &error);
                    return Err(());
                }
            };
            pages_fetched += 1;
            next_cursor = page.cursor.next;
            messages.extend(page.messages);
            if cursor.is_none() {
                if messages.iter().any(is_mirrorable_message) {
                    break;
                }
            } else if let Some(last_id) = cursor
                .as_ref()
                .and_then(|stored| stored.last_message_id.as_deref())
                && messages.iter().any(|message| message.id == last_id)
            {
                break;
            }
            if next_cursor.is_none() {
                break;
            }
            request_cursor = next_cursor.clone();
        }
        let Some(cursor) = cursor else {
            let Some((last_id, last_created)) = bootstrap_cursor(&messages) else {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    "reverse mirror bootstrap skipped: unusable newest mirror cursor metadata"
                );
                return Ok(());
            };
            let mirror_messages = sorted_mirror_messages(&messages).len();
            if mirror_messages == 0 && next_cursor.is_some() {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    reason = "bounded_window_without_mirrorable",
                    "reverse mirror bootstrap skipped: no mirrorable message in bounded window"
                );
                return Ok(());
            }
            let upsert = {
                let store = lock_store(&inner.store);
                store.upsert_cursor(chat_id, &session_id, last_id.as_deref(), last_created)
            };
            if upsert.is_err() {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error_kind = "store",
                    "reverse mirror cursor bootstrap failed"
                );
                return Err(());
            }
            tracing::info!(
                chat_id,
                session_id = %session_id,
                mirror_messages,
                "reverse mirror cursor bootstrapped without forwarding history"
            );
            return Ok(());
        };
        let pending = select_pending_mirror_messages(&messages, &cursor);
        tracing::debug!(
            chat_id,
            session_id = %session_id,
            pending = pending.len(),
            "reverse mirror selected pending mirror messages"
        );
        let mut origin_nodes = collect_origin_nodes(&messages);
        let mut origin_next_cursor = next_cursor;
        let mut origin_pages_fetched = 0usize;
        let mut previous_created = cursor.last_created;
        for message in pending {
            if !can_advance_cursor(message) {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    reason = "malformed_cursor_metadata",
                    "reverse mirror skipped malformed message without usable cursor metadata"
                );
                return Ok(());
            }
            let message_id = message.id.as_str();
            let advance = if message.kind == "assistant" {
                self.process_assistant_message(
                    chat_id,
                    &session_id,
                    message,
                    &mut origin_nodes,
                    &mut origin_next_cursor,
                    &mut origin_pages_fetched,
                )
                .await?
            } else if let Some(reason) = telegram_origin_skip_reason(message) {
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    message_id,
                    reason,
                    "reverse mirror skipped Telegram-originated message"
                );
                true
            } else {
                self.mirror_one_message(chat_id, &session_id, message)
                    .await?;
                true
            };
            if !advance {
                return Ok(());
            }
            let (next_id, next_created) = advanced_cursor(message, previous_created);
            let upsert = {
                let store = lock_store(&inner.store);
                store.upsert_cursor(chat_id, &session_id, next_id.as_deref(), next_created)
            };
            if upsert.is_err() {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error_kind = "store",
                    "reverse mirror cursor advance failed"
                );
                return Err(());
            }
            previous_created = next_created;
        }
        Ok(())
    }

    /// Mirrors one finalized assistant message when its nearest preceding user
    /// message is TUI-originated. Returns `Ok(true)` when the cursor may
    /// advance, `Ok(false)` when an unfinished partial assistant must retain
    /// the cursor and stop this polling cycle.
    #[allow(clippy::too_many_arguments)]
    async fn process_assistant_message(
        &self,
        chat_id: i64,
        session_id: &str,
        message: &SessionMessage,
        origin_nodes: &mut Vec<OriginNode>,
        origin_next_cursor: &mut Option<String>,
        origin_pages_fetched: &mut usize,
    ) -> Result<bool, ()> {
        let message_id = message.id.as_str();
        if message.finish.is_none() {
            tracing::debug!(
                chat_id,
                session_id,
                message_id,
                reason = "assistant_incomplete",
                "reverse mirror waiting for assistant completion"
            );
            return Ok(false);
        }
        let Some(text) = message.assistant_text() else {
            tracing::info!(
                chat_id,
                session_id,
                message_id,
                reason = "empty_assistant_text",
                "reverse mirror skipped empty assistant message"
            );
            return Ok(true);
        };
        if text.trim().is_empty() {
            tracing::info!(
                chat_id,
                session_id,
                message_id,
                reason = "empty_assistant_text",
                "reverse mirror skipped empty assistant message"
            );
            return Ok(true);
        }
        match self
            .resolve_assistant_origin(
                chat_id,
                session_id,
                &message.id,
                origin_nodes,
                origin_next_cursor,
                origin_pages_fetched,
            )
            .await?
        {
            OriginResolution::Paused => return Ok(false),
            OriginResolution::Unknown => {
                tracing::warn!(
                    chat_id,
                    session_id,
                    message_id,
                    reason = "assistant_origin_unknown",
                    "reverse mirror skipped assistant message with unknown origin"
                );
                return Ok(true);
            }
            OriginResolution::Origin(AssistantOrigin::Telegram(reason)) => {
                tracing::info!(
                    chat_id,
                    session_id,
                    message_id,
                    reason = "assistant_telegram_origin",
                    origin_reason = reason,
                    "reverse mirror skipped Telegram-originated assistant message"
                );
                return Ok(true);
            }
            OriginResolution::Origin(AssistantOrigin::Tui) => {}
            OriginResolution::Origin(AssistantOrigin::Unknown) => {
                tracing::warn!(
                    chat_id,
                    session_id,
                    message_id,
                    reason = "assistant_origin_unknown",
                    "reverse mirror skipped assistant message with unknown origin"
                );
                return Ok(true);
            }
        }
        let chunks = build_assistant_text_chunks(&text, self.label());
        if chunks.is_empty() {
            return Ok(true);
        }
        let chunks_count = chunks.len();
        for chunk in chunks {
            if let Err(error) = self
                .inner
                .telegram
                .send_formatted_message(chat_id, &chunk, "HTML")
                .await
            {
                log_telegram_failure(chat_id, session_id, message_id, "text_send_failed", &error);
                return Err(());
            }
        }
        tracing::info!(
            chat_id,
            session_id,
            message_id,
            role = "assistant",
            images = 0usize,
            text_chunks = chunks_count,
            "reverse mirror message delivered"
        );
        Ok(true)
    }

    async fn resolve_assistant_origin(
        &self,
        chat_id: i64,
        session_id: &str,
        assistant_id: &str,
        origin_nodes: &mut Vec<OriginNode>,
        origin_next_cursor: &mut Option<String>,
        origin_pages_fetched: &mut usize,
    ) -> Result<OriginResolution, ()> {
        loop {
            if let Some(origin) = resolve_origin_in_nodes(origin_nodes, assistant_id) {
                return Ok(OriginResolution::Origin(origin));
            }
            if *origin_pages_fetched >= MIRROR_MAX_ORIGIN_LOOKUP_PAGES {
                return Ok(OriginResolution::Unknown);
            }
            let Some(cursor) = origin_next_cursor.clone() else {
                return Ok(OriginResolution::Unknown);
            };
            // Follow the same unfiltered cursor chain as the first message
            // page (cursor requests omit order and keep the same type filter);
            // only user nodes are retained for origin resolution.
            let page = match self
                .inner
                .opencode
                .session_messages_page(
                    session_id,
                    MIRROR_MESSAGE_PAGE_LIMIT,
                    SessionMessageOrder::Desc,
                    None,
                    Some(&cursor),
                )
                .await
            {
                Ok(page) => page,
                Err(OpencodeError::Api { status: 404, .. }) => {
                    self.pause_unavailable(chat_id, session_id, "session_not_found")
                        .await;
                    return Ok(OriginResolution::Paused);
                }
                Err(error) => {
                    log_opencode_failure(chat_id, session_id, "origin_lookup_failed", &error);
                    return Err(());
                }
            };
            *origin_pages_fetched += 1;
            *origin_next_cursor = page.cursor.next;
            for message in page.messages {
                if message.kind == "user" {
                    origin_nodes.push(origin_node(&message));
                }
            }
        }
    }

    fn project_path(&self, chat_id: i64) -> Result<Option<PathBuf>, StoreError> {
        let stored = {
            let store = lock_store(&self.inner.store);
            store.get_project(chat_id)?
        };
        if let Some(name) = stored
            && let Some(path) = self.inner.projects.get(&name)
        {
            return Ok(Some(path.clone()));
        }
        Ok(self.inner.projects.values().next().cloned())
    }

    async fn mirror_one_message(
        &self,
        chat_id: i64,
        session_id: &str,
        message: &SessionMessage,
    ) -> Result<(), ()> {
        let message_id = message.id.as_str();
        let text = message
            .text
            .as_deref()
            .filter(|text| !text.trim().is_empty());
        let validation = validate_mirror_images(&message.files);
        for (reason, count) in &validation.skipped {
            tracing::info!(
                chat_id,
                session_id,
                message_id,
                reason = *reason,
                count = *count,
                "reverse mirror attachment skipped"
            );
        }
        if text.is_none() && validation.images.is_empty() {
            tracing::info!(
                chat_id,
                session_id,
                message_id,
                reason = "unsupported_content",
                "reverse mirror skipped unsupported user message"
            );
            return Ok(());
        }
        let images = &validation.images;
        let image_count = images.len();
        let text_chunks_count;
        if !images.is_empty() {
            let signature = signature_html(self.label());
            let (first_caption, send_text) = match text {
                Some(text) => {
                    let candidate = format!("{}\n{signature}", escape_html_text(text));
                    if utf16_len(&candidate) <= MIRROR_MAX_CAPTION_UTF16_UNITS {
                        (candidate, false)
                    } else {
                        (signature, true)
                    }
                }
                None => (signature, false),
            };
            for (index, image) in images.iter().enumerate() {
                let (caption, parse_mode) = if index == 0 {
                    (Some(first_caption.as_str()), Some("HTML"))
                } else {
                    (None, None)
                };
                if let Err(error) = self
                    .inner
                    .telegram
                    .send_photo(chat_id, &image.bytes, image.mime, caption, parse_mode)
                    .await
                {
                    log_telegram_failure(
                        chat_id,
                        session_id,
                        message_id,
                        "photo_send_failed",
                        &error,
                    );
                    return Err(());
                }
            }
            if send_text {
                let text = text.unwrap_or_default();
                let chunks = build_text_chunks(text, self.label());
                text_chunks_count = chunks.len();
                for chunk in chunks {
                    if let Err(error) = self
                        .inner
                        .telegram
                        .send_formatted_message(chat_id, &chunk, "HTML")
                        .await
                    {
                        log_telegram_failure(
                            chat_id,
                            session_id,
                            message_id,
                            "text_send_failed",
                            &error,
                        );
                        return Err(());
                    }
                }
            } else {
                text_chunks_count = 0;
            }
        } else {
            let Some(text) = text else {
                return Ok(());
            };
            let chunks = build_text_chunks(text, self.label());
            text_chunks_count = chunks.len();
            for chunk in chunks {
                if let Err(error) = self
                    .inner
                    .telegram
                    .send_formatted_message(chat_id, &chunk, "HTML")
                    .await
                {
                    log_telegram_failure(
                        chat_id,
                        session_id,
                        message_id,
                        "text_send_failed",
                        &error,
                    );
                    return Err(());
                }
            }
        }
        tracing::info!(
            chat_id,
            session_id,
            message_id,
            role = "user",
            images = image_count,
            text_chunks = text_chunks_count,
            "reverse mirror message delivered"
        );
        Ok(())
    }

    async fn pause_unavailable(&self, chat_id: i64, session_id: &str, reason: &'static str) {
        if !self.inner.control.mark_paused(chat_id, session_id) {
            return;
        }
        tracing::warn!(
            chat_id,
            session_id,
            reason,
            "reverse mirror paused: session unavailable"
        );
        if let Err(error) = self
            .inner
            .telegram
            .send_message(chat_id, MIRROR_PAUSED_NOTICE)
            .await
        {
            log_telegram_failure(
                chat_id,
                session_id,
                "pause_notice",
                "pause_notice_failed",
                &error,
            );
        }
    }
}

fn session_location_matches_project(session: &Session, project_path: &Path) -> bool {
    session
        .location
        .as_ref()
        .is_some_and(|location| location.directory.as_os_str() == project_path.as_os_str())
}

fn opencode_error_kind(error: &OpencodeError) -> &'static str {
    match error {
        OpencodeError::InvalidBaseUrl => "invalid_base_url",
        OpencodeError::InvalidTimeout => "invalid_timeout",
        OpencodeError::InvalidRequest(_) => "invalid_request",
        OpencodeError::Transport(_) => "transport",
        OpencodeError::Api { .. } => "api",
        OpencodeError::InvalidResponse(_) => "invalid_response",
        OpencodeError::VersionMismatch { .. } => "version_mismatch",
    }
}

fn opencode_error_status(error: &OpencodeError) -> Option<u16> {
    match error {
        OpencodeError::Api { status, .. } => Some(*status),
        _ => None,
    }
}

fn log_opencode_failure(
    chat_id: i64,
    session_id: &str,
    event: &'static str,
    error: &OpencodeError,
) {
    let status = opencode_error_status(error);
    tracing::warn!(
        chat_id,
        session_id,
        event,
        error_kind = opencode_error_kind(error),
        status,
        "reverse mirror backend request failed"
    );
}

fn telegram_error_kind(error: &TelegramError) -> &'static str {
    match error {
        TelegramError::Request(_) => "request",
        TelegramError::Api { .. } => "api",
        TelegramError::InvalidResponse(_) => "invalid_response",
        TelegramError::InvalidBaseUrl => "invalid_base_url",
        TelegramError::InvalidRequest(_) => "invalid_request",
        TelegramError::FileTooLarge => "file_too_large",
    }
}

fn telegram_error_status(error: &TelegramError) -> Option<i64> {
    match error {
        TelegramError::Api { error_code, .. } => Some(*error_code),
        _ => None,
    }
}

fn log_telegram_failure(
    chat_id: i64,
    session_id: &str,
    message_id: &str,
    event: &'static str,
    error: &TelegramError,
) {
    let status = telegram_error_status(error);
    tracing::warn!(
        chat_id,
        session_id,
        message_id,
        event,
        error_kind = telegram_error_kind(error),
        status,
        "reverse mirror Telegram send failed"
    );
}
