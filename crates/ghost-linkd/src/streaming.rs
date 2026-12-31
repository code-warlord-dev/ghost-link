//! Ephemeral Telegram streaming draft controller for active OpenCode runs.
//!
//! A per-run background task wakes on streaming text/tool events and sends at
//! most one throttled `sendMessageDraft` update per interval, always using the
//! latest coalesced preview. Each draft enables the native Stop button
//! (`can_stop` and `keep_on_stop`). Drafts are best-effort and ephemeral:
//! failures are logged without content and never affect SSE handling or final
//! delivery. The final answer still travels through the normal
//! `sendMessage`/document path.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ghost_link_opencode::{
    SessionTextDelta, SessionTextEnded, SessionTextStarted, SessionToolEvent, ToolEventStatus,
};
use ghost_link_tg::{DraftOptions, TelegramClient, TelegramError};
use tokio::sync::Notify;
use tokio::task::JoinHandle;

/// Bot API limit for `sendMessageDraft` text, in UTF-16 code units.
pub const DRAFT_MAX_UTF16_UNITS: usize = 4096;
/// Minimum interval between Telegram draft updates in production.
pub const DEFAULT_DRAFT_THROTTLE: Duration = Duration::from_secs(1);
/// Marker appended to a safely truncated draft preview.
pub const DRAFT_TRUNCATION_MARKER: char = '…';

const MAX_TEXT_SECTIONS: usize = 64;
const MAX_STORED_TEXT_UTF16_PER_SECTION: usize = DRAFT_MAX_UTF16_UNITS * 2;
const MAX_TOOL_NAMES: usize = 64;
const MAX_SEEN_EVENT_IDS: usize = 128;
const MAX_TOOL_NAME_CHARS: usize = 32;

/// Short tool status rendered in a draft preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftToolStatus {
    /// Tool call is running (called/progress/input).
    Running,
    /// Tool call completed successfully.
    Completed,
    /// Tool call failed.
    Failed,
}

impl DraftToolStatus {
    /// Stable short label used in the preview line.
    pub const fn label(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::Completed => "completed",
            Self::Failed => "failed",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
struct ToolLine {
    name: Option<String>,
    status: DraftToolStatus,
}

impl ToolLine {
    fn render(&self) -> String {
        match &self.name {
            Some(name) => format!("Tool: {name} — {}", self.status.label()),
            None => format!("Tool — {}", self.status.label()),
        }
    }
}

struct TextSection {
    assistant_message_id: Option<String>,
    ordinal: u64,
    text: String,
    utf16_units: usize,
    ended: bool,
}

/// Pure next action computed by [`DraftController::next_action`].
#[derive(Clone, PartialEq, Eq)]
pub enum DraftAction {
    /// Send this preview now.
    Send {
        /// Target private chat.
        chat_id: i64,
        /// Per-run positive draft identifier.
        draft_id: i64,
        /// Preview text within the Telegram draft limit.
        text: String,
    },
    /// Wait for the throttle interval (or an earlier wake-up) before sending.
    Wait(Duration),
    /// No new visible preview is waiting.
    Idle,
}

impl std::fmt::Debug for DraftAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Send {
                chat_id,
                draft_id,
                text,
            } => f
                .debug_struct("Send")
                .field("chat_id", chat_id)
                .field("draft_id", draft_id)
                .field("text_utf16_units", &text.encode_utf16().count())
                .finish(),
            Self::Wait(duration) => f.debug_tuple("Wait").field(duration).finish(),
            Self::Idle => f.write_str("Idle"),
        }
    }
}

/// Pure per-run draft state: text accumulation, tool line, dedup, and throttle.
///
/// All methods take caller-supplied event IDs and timestamps so behaviour is
/// deterministic and testable without sleeping.
pub struct DraftController {
    chat_id: i64,
    draft_id: i64,
    sections: Vec<TextSection>,
    tools_by_id: HashMap<String, String>,
    tool_id_order: VecDeque<String>,
    current_tool: Option<ToolLine>,
    seen_event_ids: HashSet<String>,
    seen_event_order: VecDeque<String>,
    last_attempt_at_ms: Option<u64>,
    last_attempted_text: Option<String>,
}

impl DraftController {
    /// Creates an empty controller for one active run in a private chat.
    pub fn new(chat_id: i64, draft_id: i64) -> Self {
        Self {
            chat_id,
            draft_id,
            sections: Vec::new(),
            tools_by_id: HashMap::new(),
            tool_id_order: VecDeque::new(),
            current_tool: None,
            seen_event_ids: HashSet::new(),
            seen_event_order: VecDeque::new(),
            last_attempt_at_ms: None,
            last_attempted_text: None,
        }
    }

    fn event_is_new(&mut self, event_id: Option<&str>) -> bool {
        let Some(event_id) = event_id.map(str::trim).filter(|id| !id.is_empty()) else {
            return true;
        };
        if self.seen_event_ids.contains(event_id) {
            return false;
        }
        let owned = event_id.to_owned();
        self.seen_event_ids.insert(owned.clone());
        self.seen_event_order.push_back(owned);
        while self.seen_event_order.len() > MAX_SEEN_EVENT_IDS {
            if let Some(expired) = self.seen_event_order.pop_front() {
                self.seen_event_ids.remove(&expired);
            }
        }
        true
    }

    fn section_index(&self, assistant_message_id: Option<&str>, ordinal: u64) -> Option<usize> {
        self.sections.iter().position(|section| {
            section.assistant_message_id.as_deref() == assistant_message_id
                && section.ordinal == ordinal
        })
    }

    fn ensure_section(
        &mut self,
        assistant_message_id: Option<&str>,
        ordinal: u64,
    ) -> Option<usize> {
        if let Some(index) = self.section_index(assistant_message_id, ordinal) {
            return Some(index);
        }
        if self.sections.len() >= MAX_TEXT_SECTIONS {
            return None;
        }
        self.sections.push(TextSection {
            assistant_message_id: assistant_message_id.map(str::to_owned),
            ordinal,
            text: String::new(),
            utf16_units: 0,
            ended: false,
        });
        Some(self.sections.len() - 1)
    }

    /// Applies a `session.text.started` event; registers the section only.
    pub fn apply_text_started(
        &mut self,
        event_id: Option<&str>,
        event: &SessionTextStarted,
    ) -> bool {
        if !self.event_is_new(event_id) {
            return false;
        }
        let _ = self.ensure_section(event.assistant_message_id.as_deref(), event.ordinal);
        false
    }

    /// Applies a `session.text.delta` event and returns true when visible state changed.
    pub fn apply_text_delta(&mut self, event_id: Option<&str>, event: &SessionTextDelta) -> bool {
        if !self.event_is_new(event_id) {
            return false;
        }
        if event.delta.is_empty() {
            return false;
        }
        let Some(index) = self.ensure_section(event.assistant_message_id.as_deref(), event.ordinal)
        else {
            return false;
        };
        let section = &mut self.sections[index];
        if section.ended {
            return false;
        }
        append_bounded_text(section, &event.delta)
    }

    /// Applies a `session.text.ended` event with the authoritative part text.
    pub fn apply_text_ended(&mut self, event_id: Option<&str>, event: &SessionTextEnded) -> bool {
        if !self.event_is_new(event_id) {
            return false;
        }
        let assistant_message_id = event.assistant_message_id.as_deref();
        let Some(index) = self.ensure_section(assistant_message_id, event.ordinal) else {
            return false;
        };
        let bounded = truncate_utf16(&event.text, MAX_STORED_TEXT_UTF16_PER_SECTION);
        let units = utf16_len(&bounded);
        let section = &mut self.sections[index];
        let changed = section.text != bounded || !section.ended;
        section.text = bounded;
        section.utf16_units = units;
        section.ended = true;
        changed
    }

    fn remember_tool_name(&mut self, tool_call_id: &str, name: String) {
        if !self.tools_by_id.contains_key(tool_call_id) {
            self.tool_id_order.push_back(tool_call_id.to_owned());
            while self.tool_id_order.len() > MAX_TOOL_NAMES {
                if let Some(expired) = self.tool_id_order.pop_front() {
                    self.tools_by_id.remove(&expired);
                }
            }
        }
        self.tools_by_id.insert(tool_call_id.to_owned(), name);
    }

    /// Applies a `session.tool.*` event as a short name/status line only.
    pub fn apply_tool_event(&mut self, event_id: Option<&str>, event: &SessionToolEvent) -> bool {
        if !self.event_is_new(event_id) {
            return false;
        }
        let safe_name = event.name.as_deref().and_then(sanitize_tool_name);
        if let (Some(id), Some(name)) = (event.tool_call_id.as_deref(), &safe_name) {
            self.remember_tool_name(id, name.clone());
        }
        let resolved_name = safe_name.or_else(|| {
            event
                .tool_call_id
                .as_deref()
                .and_then(|id| self.tools_by_id.get(id).cloned())
        });
        let status = match event.status {
            ToolEventStatus::InputStarted | ToolEventStatus::InputEnded => return false,
            ToolEventStatus::Called | ToolEventStatus::Progress => DraftToolStatus::Running,
            ToolEventStatus::Success => DraftToolStatus::Completed,
            ToolEventStatus::Failed => DraftToolStatus::Failed,
        };
        let next = ToolLine {
            name: resolved_name,
            status,
        };
        let changed = self.current_tool.as_ref() != Some(&next);
        self.current_tool = Some(next);
        changed
    }

    fn text_content(&self) -> String {
        let mut text = String::new();
        for section in &self.sections {
            text.push_str(&section.text);
        }
        text
    }

    /// Builds the current safe preview, capped to Telegram's draft limit.
    pub fn preview(&self) -> Option<String> {
        let text = self.text_content();
        let visible_text = !text.trim().is_empty();
        if self.current_tool.is_none() && !visible_text {
            return None;
        }
        let mut raw = String::new();
        if let Some(tool) = &self.current_tool {
            raw.push_str(&tool.render());
            if visible_text {
                raw.push_str("\n\n");
                raw.push_str(&text);
            }
        } else {
            raw.push_str(&text);
        }
        let sanitized = sanitize_preview_text(&raw);
        if sanitized.trim().is_empty() {
            return None;
        }
        Some(truncate_utf16(&sanitized, DRAFT_MAX_UTF16_UNITS))
    }

    /// Computes the next send/wait/idle action for `now_ms` and `throttle`.
    pub fn next_action(&self, now_ms: u64, throttle: Duration) -> DraftAction {
        let Some(preview) = self.preview() else {
            return DraftAction::Idle;
        };
        if self.last_attempted_text.as_deref() == Some(preview.as_str()) {
            return DraftAction::Idle;
        }
        let throttle_ms = u64::try_from(throttle.as_millis()).unwrap_or(u64::MAX);
        let send = || DraftAction::Send {
            chat_id: self.chat_id,
            draft_id: self.draft_id,
            text: preview.clone(),
        };
        match self.last_attempt_at_ms {
            None => send(),
            Some(last) => {
                let elapsed = now_ms.saturating_sub(last);
                if elapsed >= throttle_ms {
                    send()
                } else {
                    DraftAction::Wait(Duration::from_millis(throttle_ms - elapsed))
                }
            }
        }
    }

    /// Records an attempted draft send (successful or failed) to enforce
    /// throttling and changed-only updates without retrying the same text.
    pub fn record_attempt(&mut self, now_ms: u64, text: String) {
        self.last_attempt_at_ms = Some(now_ms);
        self.last_attempted_text = Some(text);
    }
}

fn append_bounded_text(section: &mut TextSection, fragment: &str) -> bool {
    if section.utf16_units >= MAX_STORED_TEXT_UTF16_PER_SECTION {
        return false;
    }
    let available = MAX_STORED_TEXT_UTF16_PER_SECTION - section.utf16_units;
    let mut added = 0usize;
    let mut appended = String::new();
    for ch in fragment.chars() {
        let units = ch.len_utf16();
        if added + units > available {
            break;
        }
        appended.push(ch);
        added += units;
    }
    if appended.is_empty() {
        return false;
    }
    section.text.push_str(&appended);
    section.utf16_units += added;
    true
}

/// Returns a safe short tool name identifier, or `None` for anything else.
///
/// Only trimmed ASCII letters/digits plus `_`, `-`, and `.` up to 32 characters
/// are accepted. Raw tool arguments, commands, JSON, and arbitrary payloads are
/// rejected and fall back to a generic tool line.
pub fn sanitize_tool_name(raw: &str) -> Option<String> {
    let name = raw.trim();
    if name.is_empty() || name.chars().count() > MAX_TOOL_NAME_CHARS {
        return None;
    }
    if !name
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
    {
        return None;
    }
    Some(name.to_owned())
}

fn sanitize_preview_text(text: &str) -> String {
    text.chars()
        .map(|ch| {
            if ch.is_control() && ch != '\n' && ch != '\t' {
                ' '
            } else {
                ch
            }
        })
        .collect()
}

/// Number of UTF-16 code units in `text`.
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// Truncates `text` to at most `max_utf16` UTF-16 code units on a Unicode
/// scalar boundary, appending [`DRAFT_TRUNCATION_MARKER`] when shortened.
pub fn truncate_utf16(text: &str, max_utf16: usize) -> String {
    if utf16_len(text) <= max_utf16 {
        return text.to_owned();
    }
    if max_utf16 == 0 {
        return String::new();
    }
    let budget = max_utf16 - 1;
    let mut out = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let units = ch.len_utf16();
        if used + units > budget {
            break;
        }
        out.push(ch);
        used += units;
    }
    out.push(DRAFT_TRUNCATION_MARKER);
    out
}

/// Shared state wrapper for a spawned draft worker.
pub struct DraftHandle {
    session_id: String,
    state: Arc<Mutex<DraftController>>,
    wake: Arc<Notify>,
    task: JoinHandle<()>,
}

impl DraftHandle {
    /// Creates a controller and spawns its single background sender task.
    pub fn spawn(
        telegram: Arc<TelegramClient>,
        session_id: String,
        chat_id: i64,
        draft_id: i64,
        throttle: Duration,
    ) -> Self {
        let state = Arc::new(Mutex::new(DraftController::new(chat_id, draft_id)));
        let wake = Arc::new(Notify::new());
        let worker_state = Arc::clone(&state);
        let worker_wake = Arc::clone(&wake);
        let task = tokio::spawn(async move {
            draft_worker(telegram, worker_state, worker_wake, throttle).await;
        });
        Self {
            session_id,
            state,
            wake,
            task,
        }
    }

    /// Session this draft stream belongs to.
    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    /// Applies a text-started event and wakes the worker when state changed.
    pub fn apply_text_started(&self, event_id: Option<&str>, event: &SessionTextStarted) -> bool {
        self.update(|controller| controller.apply_text_started(event_id, event))
    }

    /// Applies a text-delta event and wakes the worker when state changed.
    pub fn apply_text_delta(&self, event_id: Option<&str>, event: &SessionTextDelta) -> bool {
        self.update(|controller| controller.apply_text_delta(event_id, event))
    }

    /// Applies a text-ended event and wakes the worker when state changed.
    pub fn apply_text_ended(&self, event_id: Option<&str>, event: &SessionTextEnded) -> bool {
        self.update(|controller| controller.apply_text_ended(event_id, event))
    }

    /// Applies a tool lifecycle event and wakes the worker when state changed.
    pub fn apply_tool_event(&self, event_id: Option<&str>, event: &SessionToolEvent) -> bool {
        self.update(|controller| controller.apply_tool_event(event_id, event))
    }

    fn update(&self, apply: impl FnOnce(&mut DraftController) -> bool) -> bool {
        let changed = {
            let mut controller = lock_controller(&self.state);
            apply(&mut controller)
        };
        if changed {
            self.wake.notify_one();
        }
        changed
    }

    /// Aborts and awaits the sender task, discarding any pending draft update.
    pub async fn stop(mut self) {
        self.task.abort();
        let _ = (&mut self.task).await;
    }
}

impl Drop for DraftHandle {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn lock_controller(state: &Mutex<DraftController>) -> MutexGuard<'_, DraftController> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

async fn draft_worker(
    telegram: Arc<TelegramClient>,
    state: Arc<Mutex<DraftController>>,
    wake: Arc<Notify>,
    throttle: Duration,
) {
    let started = tokio::time::Instant::now();
    loop {
        let action = {
            let controller = lock_controller(&state);
            controller.next_action(elapsed_ms(started), throttle)
        };
        match action {
            DraftAction::Send {
                chat_id,
                draft_id,
                text,
            } => {
                let result = telegram
                    .send_message_draft_with_options(
                        chat_id,
                        draft_id,
                        &text,
                        DraftOptions::stoppable(),
                    )
                    .await;
                let now_ms = elapsed_ms(started);
                {
                    let mut controller = lock_controller(&state);
                    controller.record_attempt(now_ms, text);
                }
                if let Err(error) = result {
                    let (error_kind, error_code) = draft_error_fields(&error);
                    tracing::debug!(
                        chat_id,
                        draft_id,
                        error_kind,
                        error_code = ?error_code,
                        "Telegram draft update failed; continuing without blocking the run"
                    );
                }
            }
            DraftAction::Wait(duration) => {
                // New previews coalesce into the same due time, so no early
                // wake-up is needed while throttled.
                tokio::time::sleep(duration).await;
            }
            DraftAction::Idle => {
                wake.notified().await;
            }
        }
    }
}

fn elapsed_ms(started: tokio::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)
}

fn draft_error_fields(error: &TelegramError) -> (&'static str, Option<i64>) {
    match error {
        TelegramError::Api { error_code, .. } => ("api", Some(*error_code)),
        TelegramError::Request(_) => ("request", None),
        TelegramError::InvalidResponse(_) => ("invalid_response", None),
        TelegramError::InvalidBaseUrl => ("invalid_base_url", None),
        TelegramError::InvalidRequest(_) => ("invalid_request", None),
        TelegramError::FileTooLarge => ("file_too_large", None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT_ID: i64 = 123_456_789;
    const DRAFT_ID: i64 = 7;
    const THROTTLE: Duration = Duration::from_secs(1);

    fn delta(assistant_message_id: &str, ordinal: u64, delta: &str) -> SessionTextDelta {
        SessionTextDelta {
            session_id: "ses_test".to_owned(),
            assistant_message_id: Some(assistant_message_id.to_owned()),
            ordinal,
            delta: delta.to_owned(),
        }
    }

    fn ended(assistant_message_id: &str, ordinal: u64, text: &str) -> SessionTextEnded {
        SessionTextEnded {
            session_id: "ses_test".to_owned(),
            assistant_message_id: Some(assistant_message_id.to_owned()),
            ordinal,
            text: text.to_owned(),
        }
    }

    fn started(assistant_message_id: &str, ordinal: u64) -> SessionTextStarted {
        SessionTextStarted {
            session_id: "ses_test".to_owned(),
            assistant_message_id: Some(assistant_message_id.to_owned()),
            ordinal,
        }
    }

    fn tool(id: Option<&str>, name: Option<&str>, status: ToolEventStatus) -> SessionToolEvent {
        SessionToolEvent {
            session_id: "ses_test".to_owned(),
            assistant_message_id: Some("msg_a".to_owned()),
            tool_call_id: id.map(str::to_owned),
            name: name.map(str::to_owned),
            status,
        }
    }

    #[test]
    fn throttle_is_one_second_changed_only_and_coalesces_latest_preview() {
        let mut controller = DraftController::new(CHAT_ID, DRAFT_ID);
        assert_eq!(controller.preview(), None);
        assert_eq!(controller.next_action(0, THROTTLE), DraftAction::Idle);

        assert!(controller.apply_text_delta(Some("e1"), &delta("msg_a", 0, "Hel")));
        assert_eq!(controller.preview().as_deref(), Some("Hel"));
        assert_eq!(
            controller.next_action(0, THROTTLE),
            DraftAction::Send {
                chat_id: CHAT_ID,
                draft_id: DRAFT_ID,
                text: "Hel".to_owned(),
            }
        );
        controller.record_attempt(0, "Hel".to_owned());
        assert_eq!(controller.next_action(0, THROTTLE), DraftAction::Idle);
        assert_eq!(controller.next_action(500, THROTTLE), DraftAction::Idle);

        assert!(controller.apply_text_delta(Some("e2"), &delta("msg_a", 0, "lo")));
        assert_eq!(controller.preview().as_deref(), Some("Hello"));
        assert_eq!(
            controller.next_action(200, THROTTLE),
            DraftAction::Wait(Duration::from_millis(800))
        );
        assert!(controller.apply_text_delta(Some("e3"), &delta("msg_a", 0, "!")));
        assert_eq!(controller.preview().as_deref(), Some("Hello!"));
        assert_eq!(
            controller.next_action(999, THROTTLE),
            DraftAction::Wait(Duration::from_millis(1))
        );
        assert_eq!(
            controller.next_action(1000, THROTTLE),
            DraftAction::Send {
                chat_id: CHAT_ID,
                draft_id: DRAFT_ID,
                text: "Hello!".to_owned(),
            },
            "latest coalesced preview is sent at the throttle boundary"
        );

        controller.record_attempt(1500, "Hello!".to_owned());
        assert_eq!(controller.next_action(2000, THROTTLE), DraftAction::Idle);

        // Duplicate event IDs and empty deltas do not change state or bypass throttle.
        assert!(!controller.apply_text_delta(Some("e2"), &delta("msg_a", 0, "lo")));
        assert!(!controller.apply_text_delta(Some("e4"), &delta("msg_a", 0, "")));
        assert_eq!(controller.preview().as_deref(), Some("Hello!"));

        // A failed attempt still records the attempted text, so identical
        // previews are not retried until new visible content arrives.
        let mut failed = DraftController::new(CHAT_ID, 8);
        assert!(failed.apply_text_delta(Some("e1"), &delta("msg_a", 0, "first")));
        assert_eq!(
            failed.next_action(0, THROTTLE),
            DraftAction::Send {
                chat_id: CHAT_ID,
                draft_id: 8,
                text: "first".to_owned(),
            }
        );
        failed.record_attempt(100, "first".to_owned());
        assert_eq!(failed.next_action(500, THROTTLE), DraftAction::Idle);
        assert!(failed.apply_text_delta(Some("e2"), &delta("msg_a", 0, " second")));
        assert_eq!(
            failed.next_action(500, THROTTLE),
            DraftAction::Wait(Duration::from_millis(600))
        );
        assert_eq!(
            failed.next_action(1100, THROTTLE),
            DraftAction::Send {
                chat_id: CHAT_ID,
                draft_id: 8,
                text: "first second".to_owned(),
            }
        );
    }

    #[test]
    fn tool_line_shows_only_safe_name_and_status_with_text() {
        let mut controller = DraftController::new(CHAT_ID, DRAFT_ID);
        controller.apply_text_delta(Some("e1"), &delta("msg_a", 0, "Working"));
        assert_eq!(controller.preview().as_deref(), Some("Working"));

        assert!(controller.apply_tool_event(
            Some("e2"),
            &tool(Some("call_1"), Some("shell"), ToolEventStatus::Called)
        ));
        assert_eq!(
            controller.preview().as_deref(),
            Some("Tool: shell — running\n\nWorking")
        );
        // Duplicate event id is ignored.
        assert!(!controller.apply_tool_event(
            Some("e2"),
            &tool(Some("call_1"), Some("shell"), ToolEventStatus::Called)
        ));
        // Progress without a repeated name resolves through the call id.
        assert!(!controller.apply_tool_event(
            Some("e3"),
            &tool(Some("call_1"), None, ToolEventStatus::Progress)
        ));
        assert!(controller.apply_tool_event(
            Some("e4"),
            &tool(Some("call_1"), None, ToolEventStatus::Success)
        ));
        assert_eq!(
            controller.preview().as_deref(),
            Some("Tool: shell — completed\n\nWorking")
        );
        assert!(controller.apply_tool_event(
            Some("e5"),
            &tool(Some("call_2"), Some("read"), ToolEventStatus::Called)
        ));
        assert_eq!(
            controller.preview().as_deref(),
            Some("Tool: read — running\n\nWorking")
        );
        assert!(controller.apply_tool_event(
            Some("e6"),
            &tool(Some("call_2"), None, ToolEventStatus::Failed)
        ));
        assert_eq!(
            controller.preview().as_deref(),
            Some("Tool: read — failed\n\nWorking")
        );

        // Unsafe names and raw input never appear.
        assert!(controller.apply_tool_event(
            Some("e7"),
            &tool(
                Some("call_3"),
                Some("shell; rm -rf / --secret-command"),
                ToolEventStatus::Called
            )
        ));
        assert_eq!(
            controller.preview().as_deref(),
            Some("Tool — running\n\nWorking")
        );
        for forbidden in ["secret", "rm -rf", "command", "{"] {
            assert!(!controller.preview().unwrap().contains(forbidden));
        }

        // Input lifecycle events never register a visible tool line.
        let mut input_only = DraftController::new(CHAT_ID, 2);
        assert!(!input_only.apply_tool_event(
            Some("e1"),
            &tool(Some("call_9"), Some("shell"), ToolEventStatus::InputStarted)
        ));
        assert!(!input_only.apply_tool_event(
            Some("e2"),
            &tool(Some("call_9"), Some("shell"), ToolEventStatus::InputEnded)
        ));
        assert_eq!(input_only.preview(), None);
        assert!(input_only.apply_tool_event(
            Some("e3"),
            &tool(Some("call_9"), None, ToolEventStatus::Called)
        ));
        assert_eq!(
            input_only.preview().as_deref(),
            Some("Tool: shell — running")
        );
    }

    #[test]
    fn preview_is_truncated_safely_to_utf16_limit_with_ellipsis() {
        let mut controller = DraftController::new(CHAT_ID, DRAFT_ID);
        let exact = "a".repeat(DRAFT_MAX_UTF16_UNITS);
        controller.apply_text_delta(Some("e1"), &delta("msg_a", 0, &exact));
        let preview = controller.preview().unwrap();
        assert_eq!(utf16_len(&preview), DRAFT_MAX_UTF16_UNITS);
        assert!(!preview.contains(DRAFT_TRUNCATION_MARKER));

        let mut long = DraftController::new(CHAT_ID, DRAFT_ID);
        let too_long = "a".repeat(DRAFT_MAX_UTF16_UNITS + 100);
        long.apply_text_delta(Some("e1"), &delta("msg_a", 0, &too_long));
        let preview = long.preview().unwrap();
        assert_eq!(utf16_len(&preview), DRAFT_MAX_UTF16_UNITS);
        assert!(preview.ends_with(DRAFT_TRUNCATION_MARKER));
        assert_eq!(preview.chars().filter(|ch| *ch == 'a').count(), 4095);

        let mut emoji = DraftController::new(CHAT_ID, DRAFT_ID);
        let emojis = "😀".repeat(3000);
        emoji.apply_text_delta(Some("e1"), &delta("msg_a", 0, &emojis));
        let preview = emoji.preview().unwrap();
        assert!(utf16_len(&preview) <= DRAFT_MAX_UTF16_UNITS);
        assert!(preview.ends_with(DRAFT_TRUNCATION_MARKER));
        assert!(
            preview
                .chars()
                .all(|ch| ch == '😀' || ch == DRAFT_TRUNCATION_MARKER)
        );
        let expected_emojis = (DRAFT_MAX_UTF16_UNITS - 1) / 2;
        assert_eq!(
            preview.chars().filter(|ch| *ch == '😀').count(),
            expected_emojis
        );

        // Tool line is included in the limit and control characters are flattened.
        let mut with_tool = DraftController::new(CHAT_ID, DRAFT_ID);
        with_tool.apply_tool_event(
            Some("e1"),
            &tool(Some("call_1"), Some("shell"), ToolEventStatus::Called),
        );
        let noisy = format!("line\0{}\nend", "b".repeat(5000));
        with_tool.apply_text_delta(Some("e2"), &delta("msg_a", 0, &noisy));
        let preview = with_tool.preview().unwrap();
        assert!(utf16_len(&preview) <= DRAFT_MAX_UTF16_UNITS);
        assert!(preview.starts_with("Tool: shell — running\n\nline b"));
        assert!(preview.ends_with(DRAFT_TRUNCATION_MARKER));
    }

    #[test]
    fn ended_text_is_authoritative_and_multi_part_text_is_accumulated() {
        let mut controller = DraftController::new(CHAT_ID, DRAFT_ID);
        assert!(!controller.apply_text_started(Some("e1"), &started("msg_a", 0)));
        assert!(controller.apply_text_delta(Some("e2"), &delta("msg_a", 0, "Hel")));
        assert_eq!(controller.preview().as_deref(), Some("Hel"));
        assert!(controller.apply_text_ended(Some("e3"), &ended("msg_a", 0, "Hello")));
        assert_eq!(controller.preview().as_deref(), Some("Hello"));
        // Late deltas after ended are stale and ignored.
        assert!(!controller.apply_text_delta(Some("e4"), &delta("msg_a", 0, " stale")));
        assert_eq!(controller.preview().as_deref(), Some("Hello"));

        // A second ordinal appends and an ended-only event recovers missed deltas.
        assert!(controller.apply_text_ended(Some("e5"), &ended("msg_a", 1, " world")));
        assert_eq!(controller.preview().as_deref(), Some("Hello world"));
        assert!(controller.apply_text_ended(Some("e6"), &ended("msg_b", 0, "!")));
        assert_eq!(controller.preview().as_deref(), Some("Hello world!"));

        // Re-delivered ended event with a new id but identical text is unchanged.
        assert!(!controller.apply_text_ended(Some("e7"), &ended("msg_b", 0, "!")));
        // Tokens without event IDs are accepted without deduplication.
        let mut no_ids = DraftController::new(CHAT_ID, DRAFT_ID);
        assert!(no_ids.apply_text_delta(None, &delta("msg_a", 0, "a")));
        assert!(no_ids.apply_text_delta(None, &delta("msg_a", 0, "b")));
        assert_eq!(no_ids.preview().as_deref(), Some("ab"));
    }

    #[test]
    fn tool_name_sanitizer_accepts_only_short_safe_identifiers() {
        assert_eq!(sanitize_tool_name("shell"), Some("shell".to_owned()));
        assert_eq!(
            sanitize_tool_name(" mcp_tool-1.v2 "),
            Some("mcp_tool-1.v2".to_owned())
        );
        for raw in [
            "",
            "   ",
            "shell command",
            "shell;rm",
            "{\"name\":\"shell\"}",
            "tool/path",
            "a".repeat(33).as_str(),
        ] {
            assert_eq!(sanitize_tool_name(raw), None, "{raw:?}");
        }
    }
}
