//! Wire types and event payload decoders for the OpenCode 2.7.0 API.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::OpencodeError;

/// Pinned OpenCode server version supported by this adapter.
pub const PINNED_OPENCODE_VERSION: &str = "2.7.0";

/// Response body of `GET /api/info`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServerInfo {
    /// OpenCode server version, validated against [`PINNED_OPENCODE_VERSION`] by the client.
    pub version: String,
    /// Server process ID, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u64>,
    /// Server hostname, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    /// Advertised server URLs.
    #[serde(default)]
    pub urls: Vec<String>,
    /// Server paths, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paths: Option<Map<String, Value>>,
    /// Server capability flags.
    #[serde(default)]
    pub capabilities: Map<String, Value>,
    /// Unknown fields kept for forward compatibility.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Session location supplied to OpenCode.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SessionLocation {
    /// Project working directory.
    pub directory: PathBuf,
}

/// Request body of `POST /api/session`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CreateSessionRequest {
    /// Optional client-generated idempotency ID (`ses...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Session location.
    pub location: SessionLocation,
    /// Optional session title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// Reference to an OpenCode model on a session or request.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelRef {
    /// Model identifier within the provider (for example `gpt-5`).
    pub id: String,
    /// Provider identifier (for example `openai`).
    #[serde(rename = "providerID")]
    pub provider_id: String,
    /// Optional model variant (for example `high`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
}

/// OpenCode session summary.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Session {
    /// Session ID.
    pub id: String,
    /// Project ID, when reported.
    #[serde(rename = "projectID", default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Session title, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Selected model for the session, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelRef>,
    /// Session location, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<SessionLocation>,
    /// Creation/update timestamps, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<RecordTime>,
}

/// OpenCode `Session.Info` wire type used by create/list/get session calls.
pub type SessionInfo = Session;

/// Minimal OpenCode `Model.Info` entry returned by `GET /api/model`.
///
/// Only the fields needed for listing and selection are decoded; unknown
/// metadata fields (capabilities, variants, time, cost, limit, and future
/// additions) are ignored for forward compatibility.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ModelInfo {
    /// Catalog model ID.
    pub id: String,
    /// Model identifier within the provider.
    #[serde(rename = "modelID")]
    pub model_id: String,
    /// Provider identifier.
    #[serde(rename = "providerID")]
    pub provider_id: String,
    /// Display name, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the model is enabled, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Lifecycle status (for example `active` or `deprecated`), when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// Millisecond timestamps reported on OpenCode records.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordTime {
    /// Creation time in epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    /// Last update time in epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<i64>,
}

/// Prompt delivery mode.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Delivery {
    /// Deliver after the current execution step finishes, or immediately when idle.
    Queue,
    /// Deliver at the next step boundary of an active execution.
    Steer,
}

impl Delivery {
    /// Lowercase wire value used by OpenCode.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Steer => "steer",
        }
    }
}

/// Request body of `POST /api/session/{id}/prompt`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptRequest {
    /// Optional client-generated idempotency ID (`msg...`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Prompt text.
    pub text: String,
    /// Explicit delivery mode.
    pub delivery: Delivery,
    /// Optional `resume` flag; OpenCode defaults to `true` when omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<bool>,
}

/// Inbox item returned immediately by `POST /api/session/{id}/prompt`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PromptInboxItem {
    /// Inbox/message ID.
    pub id: String,
    /// Session ID.
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// Creation time, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<RecordTime>,
    /// Inbox item type, usually `user`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Item payload, for example `{"text": "..."}`.
    #[serde(default)]
    pub payload: Value,
    /// Delivery mode, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub delivery: Option<Delivery>,
}

/// Timestamps reported on a session message, in Unix epoch milliseconds.
#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageTime {
    /// Creation time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    /// Time the first token arrived.
    #[serde(
        rename = "firstToken",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub first_token: Option<i64>,
    /// Time the text was streamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streamed: Option<i64>,
    /// Completion time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed: Option<i64>,
}

/// Structured error reported on an assistant or idle message.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MessageError {
    /// Error type, for example `aborted`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Human-readable error message, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// Optional HTTP-like status code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// Optional retry delay in milliseconds.
    #[serde(
        rename = "retryAfterMs",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub retry_after_ms: Option<u64>,
}

/// One part of an assistant message's `content` array.
///
/// Modeled as an open shape so unknown future part types do not break
/// reconciliation. Text extraction uses parts with `kind == "text"`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MessageContent {
    /// Part type: `text`, `reasoning`, or `tool`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Text payload for `text` and `reasoning` parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Tool call ID for `tool` parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Tool name for `tool` parts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Whether the tool call was executed, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executed: Option<bool>,
    /// Tool state (`streaming`, `running`, `completed`, or `error`), when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<Value>,
}

/// One message returned by `GET /api/session/{id}/message`.
///
/// OpenCode returns session messages newest-first. The struct keeps the fields
/// needed for reconciliation and final-answer extraction and ignores unknown
/// fields for forward compatibility.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionMessage {
    /// Message ID.
    pub id: String,
    /// Wire message type: `user`, `assistant`, `idle`, `system`, `synthetic`,
    /// `shell`, `skill`, `compaction`, `agent-switched`, `model-switched`, or
    /// `location-switched`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Timestamps, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<MessageTime>,
    /// Direct text payload of `user`, `system`, `synthetic`, or `skill` messages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Content parts of an assistant message.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub content: Vec<MessageContent>,
    /// Finish reason of an assistant message, for example `stop`, `tool-calls`,
    /// or `error`; absent on partial messages left by a server crash.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish: Option<String>,
    /// Structured error of an assistant or idle message, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<MessageError>,
    /// Outcome of an `idle` message: `succeeded`, `failed`, or `interrupted`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub outcome: Option<String>,
}

impl SessionMessage {
    /// Concatenates the text parts of an assistant message.
    ///
    /// Only `content` parts with `type == "text"` are included; reasoning and
    /// tool parts are ignored. Returns `None` for non-assistant messages, when
    /// no text part exists, or when the concatenated text is empty.
    pub fn assistant_text(&self) -> Option<String> {
        if self.kind != "assistant" {
            return None;
        }
        let mut text = String::new();
        for part in &self.content {
            if part.kind == "text"
                && let Some(fragment) = &part.text
            {
                text.push_str(fragment);
            }
        }
        if text.is_empty() { None } else { Some(text) }
    }

    /// Returns the textual payload of this message, when non-empty.
    ///
    /// Assistant messages use [`Self::assistant_text`]; other message types
    /// return their direct `text` field.
    pub fn text(&self) -> Option<String> {
        if self.kind == "assistant" {
            self.assistant_text()
        } else {
            self.text.clone().filter(|text| !text.is_empty())
        }
    }
}

/// Returns the newest non-empty assistant text from a message list.
///
/// OpenCode returns messages newest-first, so the first assistant message with
/// non-empty text is the latest assistant reply. Tool-only messages and empty
/// partial messages are skipped. Returns `None` when no assistant text exists.
pub fn assistant_text(messages: &[SessionMessage]) -> Option<String> {
    messages.iter().find_map(SessionMessage::assistant_text)
}

/// Response body of `POST /api/session/{id}/interrupt`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct InterruptResult {
    /// Whether an active execution was interrupted.
    pub interrupted: bool,
}

/// Permission decision sent to `POST /api/session/{id}/permission/{requestID}/reply`.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum PermissionDecision {
    /// Allow this single request.
    Once,
    /// Allow and save a durable project-scoped rule.
    Always,
    /// Reject the request; OpenCode also cancels other pending permissions in the session.
    Reject,
}

impl PermissionDecision {
    /// Lowercase wire value used by OpenCode.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Always => "always",
            Self::Reject => "reject",
        }
    }
}

/// Saved permission rule returned by `GET /api/permission/saved`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SavedPermission {
    /// Saved rule ID.
    pub id: String,
    /// Project ID, when reported.
    #[serde(rename = "projectID", default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
    /// Permission action.
    pub action: String,
    /// Permission resource pattern.
    pub resource: String,
    /// Creation/update timestamps, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<RecordTime>,
}

/// Envelope of an OpenCode SSE event on `GET /api/event`.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ServerEvent {
    /// Event ID, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Event time in epoch milliseconds, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<i64>,
    /// Event type, serialized as `type`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Event payload.
    #[serde(default)]
    pub data: Value,
    /// Optional location scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<Value>,
    /// Optional metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Optional durable aggregate information.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub durable: Option<Value>,
}

impl ServerEvent {
    /// Decodes a `permission.asked` event into a [`PermissionRequest`].
    pub fn permission_request(&self) -> Result<PermissionRequest, OpencodeError> {
        decode_permission_asked(self)
    }

    /// Decodes a `form.created` event into a [`FormInfo`].
    pub fn form_info(&self) -> Result<FormInfo, OpencodeError> {
        decode_form_created(self)
    }
}

/// Payload of a `permission.asked` event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PermissionRequest {
    /// Permission request ID used when replying.
    pub id: String,
    /// Session ID.
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// Permission action, for example `shell`, `edit`, or `opencode_api`.
    pub action: String,
    /// Full resources requiring approval; for shell the full command is `resources[0]`.
    pub resources: Vec<String>,
    /// Resource patterns that `always` would save; for shell the rule is `save[0]`.
    #[serde(default)]
    pub save: Vec<String>,
    /// Optional additional context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Optional source information.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
}

/// Payload of a `permission.replied` event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PermissionReplied {
    /// Session ID.
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// Permission request ID.
    #[serde(rename = "requestID")]
    pub request_id: String,
    /// Decision value reported by OpenCode (`once`, `always`, or `reject`).
    pub reply: String,
}

/// A form description shown to the user.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FormInfo {
    /// Form ID.
    pub id: String,
    /// Session ID.
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// Form title.
    pub title: String,
    /// Optional metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    /// Form fields.
    #[serde(default)]
    pub fields: Vec<FormField>,
    /// Form state; present on detail responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<FormState>,
}

/// One field in a form.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FormField {
    /// Field key used in the answer object.
    pub key: String,
    /// Human-readable field title.
    pub title: String,
    /// Optional field description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Field type, serialized as `type`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Selectable options.
    #[serde(default)]
    pub options: Vec<FormOption>,
    /// Whether free-form input is allowed in addition to options.
    #[serde(default)]
    pub custom: bool,
}

/// One selectable option in a form field.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormOption {
    /// Option value submitted in the answer object.
    pub value: String,
    /// Option label shown to the user.
    pub label: String,
    /// Optional option description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// Form settlement state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormState {
    /// State status, for example `pending`, `answered`, or `cancelled`.
    pub status: String,
    /// Optional cancellation or settlement message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

/// Payload of a `form.replied` event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct FormReplied {
    /// Form ID.
    pub id: String,
    /// Session ID.
    #[serde(rename = "sessionID")]
    pub session_id: String,
    /// Answers keyed by field key.
    pub answer: Map<String, Value>,
}

/// Payload of a `form.cancelled` event.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct FormCancelled {
    /// Form ID.
    pub id: String,
    /// Session ID.
    #[serde(rename = "sessionID")]
    pub session_id: String,
}

#[derive(Debug, Deserialize)]
struct FormCreatedData {
    form: FormInfo,
}

fn decode_data<T: serde::de::DeserializeOwned>(
    event: &ServerEvent,
    expected_kind: &str,
    payload_name: &str,
) -> Result<T, OpencodeError> {
    if event.kind != expected_kind {
        return Err(OpencodeError::InvalidResponse(format!(
            "expected {expected_kind} event"
        )));
    }
    serde_json::from_value(event.data.clone()).map_err(|_| {
        OpencodeError::InvalidResponse(format!("invalid {payload_name} event payload"))
    })
}

/// Decodes the payload of a `permission.asked` event.
pub fn decode_permission_asked(event: &ServerEvent) -> Result<PermissionRequest, OpencodeError> {
    decode_data(event, "permission.asked", "permission.asked")
}

/// Decodes the payload of a `permission.replied` event.
pub fn decode_permission_replied(event: &ServerEvent) -> Result<PermissionReplied, OpencodeError> {
    decode_data(event, "permission.replied", "permission.replied")
}

/// Decodes the payload of a `form.created` event.
pub fn decode_form_created(event: &ServerEvent) -> Result<FormInfo, OpencodeError> {
    let payload: FormCreatedData = decode_data(event, "form.created", "form.created")?;
    Ok(payload.form)
}

/// Decodes the payload of a `form.replied` event.
pub fn decode_form_replied(event: &ServerEvent) -> Result<FormReplied, OpencodeError> {
    decode_data(event, "form.replied", "form.replied")
}

/// Decodes the payload of a `form.cancelled` event.
pub fn decode_form_cancelled(event: &ServerEvent) -> Result<FormCancelled, OpencodeError> {
    decode_data(event, "form.cancelled", "form.cancelled")
}
