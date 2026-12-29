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
    /// Session location, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<SessionLocation>,
    /// Creation/update timestamps, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<RecordTime>,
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
