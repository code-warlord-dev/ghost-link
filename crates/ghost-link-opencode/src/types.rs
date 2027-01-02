//! Wire types and event payload decoders for the OpenCode 2.7.0 API.

use std::fmt;
use std::path::PathBuf;

use ghost_link_core::is_valid_model_variant;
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
    /// Explicit archived flag, when reported by OpenCode.
    #[serde(
        default,
        deserialize_with = "deserialize_optional_bool_tolerant",
        skip_serializing_if = "Option::is_none"
    )]
    pub archived: Option<bool>,
}

impl Session {
    /// Returns whether this session reports an archived marker.
    ///
    /// OpenCode 2.7.0 does not currently document an archive field on the
    /// session read response; archived or deleted sessions may instead surface
    /// as unavailable/HTTP 404. This tolerant check honours either an explicit
    /// top-level `archived` flag or a `time.archived` marker when present.
    pub fn is_archived(&self) -> bool {
        self.archived == Some(true)
            || self
                .time
                .as_ref()
                .is_some_and(|time| time.archived.is_some())
    }
}

/// OpenCode `Session.Info` wire type used by create/list/get session calls.
pub type SessionInfo = Session;

/// Maximum validated catalog variants retained per [`ModelInfo`].
pub const MAX_MODEL_VARIANTS: usize = 64;

/// Maximum accepted length of a safe catalog model `type` value.
pub const MAX_MODEL_TYPE_CHARS: usize = 64;
/// Maximum number of validated capability input entries retained per model.
pub const MAX_MODEL_INPUTS: usize = 32;

/// Minimal OpenCode `Model.Info` entry returned by `GET /api/model`.
///
/// Only the fields needed for listing, selection, and opt-in voice
/// transcription validation are decoded; unknown metadata fields (time, cost,
/// limit, and future additions) are ignored for forward compatibility.
/// Catalog `variants` entries are parsed tolerantly into validated,
/// deduplicated variant IDs; malformed `type` or `capabilities.input` values
/// never fail model listing.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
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
    /// Validated, deduplicated variant IDs advertised by the catalog, in
    /// catalog order (bounded by [`MAX_MODEL_VARIANTS`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub variants: Vec<String>,
    /// Validated catalog model type (for example `chat` or `transcription`),
    /// when reported as a safe bounded ASCII identifier.
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Validated bounded capability input identifiers parsed from
    /// `capabilities.input` (for example `text`, `image`, `audio`).
    #[serde(skip_serializing)]
    pub input: Vec<String>,
}

impl ModelInfo {
    /// Returns whether the catalog model type is `chat` or `transcription`.
    pub fn is_chat_or_transcription_type(&self) -> bool {
        self.kind.as_deref().is_some_and(|kind| {
            kind.eq_ignore_ascii_case("chat") || kind.eq_ignore_ascii_case("transcription")
        })
    }

    /// Returns whether `capabilities.input` advertises audio input support.
    pub fn supports_audio_input(&self) -> bool {
        self.input
            .iter()
            .any(|input| input.eq_ignore_ascii_case("audio"))
    }

    /// Returns whether the model is eligible for voice transcription calls.
    pub fn supports_voice_transcription(&self) -> bool {
        self.is_chat_or_transcription_type() && self.supports_audio_input()
    }
}

impl<'de> Deserialize<'de> for ModelInfo {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        use serde::de::Error as _;

        let value = Value::deserialize(deserializer)?;
        let object = value
            .as_object()
            .ok_or_else(|| D::Error::custom("model entry must be an object"))?;
        let required = |key: &str| -> Result<String, D::Error> {
            object
                .get(key)
                .and_then(Value::as_str)
                .map(str::to_owned)
                .ok_or_else(|| {
                    D::Error::custom(format!("model entry is missing string field {key}"))
                })
        };
        let id = required("id")?;
        let model_id = required("modelID")?;
        let provider_id = required("providerID")?;
        let optional_string = |key: &str| -> Result<Option<String>, D::Error> {
            match object.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(Value::String(value)) => Ok(Some(value.clone())),
                Some(_) => Err(D::Error::custom(format!(
                    "model entry field {key} must be a string"
                ))),
            }
        };
        let name = optional_string("name")?;
        let status = optional_string("status")?;
        let enabled = match object.get("enabled") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(value)) => Some(*value),
            Some(_) => {
                return Err(D::Error::custom(
                    "model entry field enabled must be a boolean",
                ));
            }
        };
        let variants = object
            .get("variants")
            .map(parse_model_variants)
            .unwrap_or_default();
        let kind = object.get("type").and_then(parse_model_type);
        let input = object
            .get("capabilities")
            .and_then(Value::as_object)
            .and_then(|capabilities| capabilities.get("input"))
            .map(parse_model_inputs)
            .unwrap_or_default();
        Ok(Self {
            id,
            model_id,
            provider_id,
            name,
            enabled,
            status,
            variants,
            kind,
            input,
        })
    }
}

fn parse_model_type(value: &Value) -> Option<String> {
    let kind = value.as_str()?;
    if kind.is_empty()
        || kind.len() > MAX_MODEL_TYPE_CHARS
        || !kind
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
    {
        return None;
    }
    Some(kind.to_owned())
}

fn parse_model_inputs(value: &Value) -> Vec<String> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut inputs = Vec::new();
    for entry in entries {
        if inputs.len() >= MAX_MODEL_INPUTS {
            break;
        }
        let Some(input) = entry.as_str() else {
            continue;
        };
        if input.is_empty()
            || input.len() > MAX_MODEL_TYPE_CHARS
            || !input.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'+' | b'.' | b'/')
            })
            || inputs.iter().any(|existing| existing == input)
        {
            continue;
        }
        inputs.push(input.to_owned());
    }
    inputs
}

fn parse_model_variants(value: &Value) -> Vec<String> {
    let Some(entries) = value.as_array() else {
        return Vec::new();
    };
    let mut variants = Vec::new();
    for entry in entries {
        if variants.len() >= MAX_MODEL_VARIANTS {
            break;
        }
        let Some(id) = entry
            .as_object()
            .and_then(|object| object.get("id"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if is_valid_model_variant(id) && !variants.iter().any(|existing| existing == id) {
            variants.push(id.to_owned());
        }
    }
    variants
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
    /// Optional archive marker timestamp/flag reported by newer servers.
    #[serde(
        default,
        deserialize_with = "deserialize_archive_timestamp",
        skip_serializing_if = "Option::is_none"
    )]
    pub archived: Option<i64>,
}

fn deserialize_optional_bool_tolerant<'de, D>(deserializer: D) -> Result<Option<bool>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(match value {
        None | Some(Value::Null) => None,
        Some(Value::Bool(value)) => Some(value),
        Some(Value::Number(number)) => number.as_i64().map(|value| value != 0),
        Some(Value::String(text)) => match text.as_str() {
            "true" => Some(true),
            "false" => Some(false),
            _ => None,
        },
        Some(_) => None,
    })
}

fn deserialize_archive_timestamp<'de, D>(deserializer: D) -> Result<Option<i64>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    Ok(match value {
        None | Some(Value::Null) => None,
        Some(Value::Bool(true)) => Some(1),
        Some(Value::Bool(false)) => None,
        Some(Value::Number(number)) => number.as_i64().filter(|value| *value > 0),
        Some(Value::String(text)) => match text.as_str() {
            "true" => Some(1),
            "false" => None,
            _ => None,
        },
        Some(_) => None,
    })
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

/// Maximum number of inline files accepted on one prompt request.
pub const MAX_PROMPT_FILES: usize = 10;
/// Maximum serialized length of one prompt file URI in bytes (20 MB).
pub const MAX_PROMPT_FILE_URI_BYTES: usize = 20 * 1024 * 1024;
/// Maximum inline image size accepted in one prompt file (10 MiB decoded).
pub const MAX_PROMPT_IMAGE_BYTES: u64 = ghost_link_core::MAX_IMAGE_ATTACHMENT_BYTES;

/// One inline file attachment of `POST /api/session/{id}/prompt`.
///
/// Mirrors the OpenCode 2.7.0 `PromptInput.FileAttachment` fields used by
/// GhostLink: a required `uri` and an optional `name`. The manual
/// [`fmt::Debug`] implementation redacts both fields so base64 image payloads
/// and filenames never appear in logs or error formatting.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PromptInputFile {
    /// Inline `data:<mime>;base64,...` URI (or server-side reference).
    pub uri: String,
    /// Optional display filename, for example `image.png`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl PromptInputFile {
    /// Builds an inline base64 data-URL attachment for a validated image.
    ///
    /// `mime` supplies the canonical MIME type and the safe `image.<ext>`
    /// filename. The bytes are encoded only in memory for the transient prompt
    /// request; callers must never log or persist the returned URI.
    pub fn image_from_bytes(mime: ghost_link_core::ImageMime, bytes: &[u8]) -> Self {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;

        Self {
            uri: format!("data:{};base64,{}", mime.as_str(), STANDARD.encode(bytes)),
            name: Some(format!("image.{}", mime.extension())),
        }
    }

    /// Builds an inline base64 data-URL attachment with a canonical album name
    /// such as `image-1.jpg` (1-based `index`).
    pub fn image_from_bytes_numbered(
        mime: ghost_link_core::ImageMime,
        bytes: &[u8],
        index: usize,
    ) -> Self {
        use base64::Engine as _;
        use base64::engine::general_purpose::STANDARD;

        Self {
            uri: format!("data:{};base64,{}", mime.as_str(), STANDARD.encode(bytes)),
            name: Some(format!("image-{index}.{}", mime.extension())),
        }
    }
}

impl fmt::Debug for PromptInputFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PromptInputFile")
            .field("uri", &"[REDACTED]")
            .field("name", &self.name.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Request body of `POST /api/session/{id}/prompt`.
///
/// `files` is omitted from the JSON body when empty so existing text-only
/// prompts keep their exact wire shape. The manual [`fmt::Debug`]
/// implementation redacts prompt text and file payloads.
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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
    /// Inline file attachments; omitted when empty.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<PromptInputFile>,
}

impl fmt::Debug for PromptRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PromptRequest")
            .field("id", &self.id)
            .field("text", &"[REDACTED]")
            .field("delivery", &self.delivery)
            .field("resume", &self.resume)
            .field("files", &self.files)
            .finish()
    }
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
#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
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

impl fmt::Debug for MessageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageError")
            .field("kind", &self.kind)
            .field("message", &self.message.as_ref().map(|_| "[REDACTED]"))
            .field("status", &self.status)
            .field("retry_after_ms", &self.retry_after_ms)
            .finish()
    }
}

/// One part of an assistant message's `content` array.
///
/// Modeled as an open shape so unknown future part types do not break
/// reconciliation. Text extraction uses parts with `kind == "text"`.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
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

impl fmt::Debug for MessageContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageContent")
            .field("kind", &self.kind)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("id", &self.id.as_ref().map(|_| "[REDACTED]"))
            .field("name", &self.name.as_ref().map(|_| "[REDACTED]"))
            .field("executed", &self.executed)
            .field("state", &self.state.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// One file entry returned on a user message.
///
/// Inline user files are reported as `{data, mime, name, source}` where `data`
/// is base64. The manual [`fmt::Debug`] implementation redacts base64 data,
/// filenames, and source metadata; unknown fields are ignored tolerantly.
#[derive(Clone, Default, Serialize, PartialEq)]
pub struct SessionFile {
    /// Base64 data payload.
    #[serde(default)]
    pub data: String,
    /// Declared MIME type, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mime: Option<String>,
    /// Optional display filename.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Optional OpenCode file source descriptor (for example `{"type":"inline"}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<Value>,
}

impl<'de> Deserialize<'de> for SessionFile {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        let Some(object) = value.as_object() else {
            return Ok(Self::default());
        };
        let data = object
            .get("data")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let mime = object
            .get("mime")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let name = object
            .get("name")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let source = object
            .get("source")
            .filter(|value| !value.is_null())
            .cloned();
        Ok(Self {
            data,
            mime,
            name,
            source,
        })
    }
}

impl fmt::Debug for SessionFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionFile")
            .field("data", &"[REDACTED]")
            .field("mime", &self.mime)
            .field("name", &self.name.as_ref().map(|_| "[REDACTED]"))
            .field("source", &self.source.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Maximum number of file entries retained from one message response.
pub const MAX_SESSION_MESSAGE_FILES: usize = 64;

fn deserialize_session_files<'de, D>(deserializer: D) -> Result<Vec<SessionFile>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<Value>::deserialize(deserializer)?;
    let Some(Value::Array(entries)) = value else {
        return Ok(Vec::new());
    };
    Ok(entries
        .into_iter()
        .take(MAX_SESSION_MESSAGE_FILES)
        .map(|entry| serde_json::from_value::<SessionFile>(entry).unwrap_or_default())
        .collect())
}

/// One message returned by `GET /api/session/{id}/message`.
///
/// OpenCode returns session messages newest-first. The struct keeps the fields
/// needed for reconciliation, final-answer extraction, and reverse mirroring
/// and ignores unknown fields for forward compatibility. The manual
/// [`fmt::Debug`] implementation redacts message text, content parts, and
/// file payloads/filenames.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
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
    /// Inline user files, when reported.
    #[serde(
        default,
        deserialize_with = "deserialize_session_files",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub files: Vec<SessionFile>,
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

impl fmt::Debug for SessionMessage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionMessage")
            .field("id", &self.id)
            .field("kind", &self.kind)
            .field("time", &self.time)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("content_parts", &self.content.len())
            .field("files", &self.files.len())
            .field("finish", &self.finish)
            .field("error", &self.error)
            .field("outcome", &self.outcome)
            .finish()
    }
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

/// Largest page size accepted by the OpenCode message listing endpoint.
pub const MAX_SESSION_MESSAGE_LIMIT: u32 = 200;
/// Maximum accepted opaque pagination cursor length in bytes.
pub const MAX_SESSION_MESSAGE_CURSOR_BYTES: usize = 4096;

/// Sort order for paginated session message listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMessageOrder {
    /// Oldest first.
    Asc,
    /// Newest first.
    Desc,
}

impl SessionMessageOrder {
    /// Wire query value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Asc => "asc",
            Self::Desc => "desc",
        }
    }
}

/// Optional message-type filter for paginated session message listing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionMessageKind {
    /// Incoming user messages.
    User,
    /// Assistant messages and steps.
    Assistant,
}

impl SessionMessageKind {
    /// Wire query value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Assistant => "assistant",
        }
    }
}

/// Opaque pagination cursors returned with a message page.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMessageCursor {
    /// Cursor for the previous (newer in descending order) page, when present.
    #[serde(default)]
    pub previous: Option<String>,
    /// Cursor for the next (older in descending order) page, when present.
    #[serde(default)]
    pub next: Option<String>,
}

/// One bounded page from `GET /api/session/{id}/message`.
#[derive(Debug, Clone, PartialEq)]
pub struct SessionMessagePage {
    /// Messages in the requested order.
    pub messages: Vec<SessionMessage>,
    /// Opaque pagination cursors.
    pub cursor: SessionMessageCursor,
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

/// Payload of a `session.text.started` event.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionTextStarted {
    /// Session ID.
    pub session_id: String,
    /// Assistant message ID, when reported.
    pub assistant_message_id: Option<String>,
    /// Ordinal of this text part within the assistant message.
    pub ordinal: u64,
}

impl fmt::Debug for SessionTextStarted {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionTextStarted")
            .field("session_id", &self.session_id)
            .field("assistant_message_id", &self.assistant_message_id)
            .field("ordinal", &self.ordinal)
            .finish()
    }
}

/// Payload of a `session.text.delta` event.
///
/// The streaming text is redacted in `Debug` so accidental logging never
/// exposes assistant content.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionTextDelta {
    /// Session ID.
    pub session_id: String,
    /// Assistant message ID, when reported.
    pub assistant_message_id: Option<String>,
    /// Ordinal of this text part within the assistant message.
    pub ordinal: u64,
    /// Incremental assistant text.
    pub delta: String,
}

impl fmt::Debug for SessionTextDelta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionTextDelta")
            .field("session_id", &self.session_id)
            .field("assistant_message_id", &self.assistant_message_id)
            .field("ordinal", &self.ordinal)
            .field(
                "delta",
                &format_args!(
                    "<redacted {} UTF-16 units>",
                    self.delta.encode_utf16().count()
                ),
            )
            .finish()
    }
}

/// Payload of a `session.text.ended` event.
///
/// The accumulated text is redacted in `Debug` so accidental logging never
/// exposes assistant content.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionTextEnded {
    /// Session ID.
    pub session_id: String,
    /// Assistant message ID, when reported.
    pub assistant_message_id: Option<String>,
    /// Ordinal of this text part within the assistant message.
    pub ordinal: u64,
    /// Authoritative text of this text part.
    pub text: String,
}

impl fmt::Debug for SessionTextEnded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionTextEnded")
            .field("session_id", &self.session_id)
            .field("assistant_message_id", &self.assistant_message_id)
            .field("ordinal", &self.ordinal)
            .field(
                "text",
                &format_args!(
                    "<redacted {} UTF-16 units>",
                    self.text.encode_utf16().count()
                ),
            )
            .finish()
    }
}

/// Lifecycle status carried by a `session.tool.*` streaming event.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolEventStatus {
    /// Tool input is being assembled (`session.tool.input.started`).
    InputStarted,
    /// Tool input assembly ended (`session.tool.input.ended`).
    InputEnded,
    /// Tool execution was invoked (`session.tool.called`).
    Called,
    /// Tool reported progress (`session.tool.progress`).
    Progress,
    /// Tool succeeded (`session.tool.success`).
    Success,
    /// Tool failed (`session.tool.failed`).
    Failed,
}

impl ToolEventStatus {
    /// Short stable status label for display.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::InputStarted | Self::InputEnded | Self::Called | Self::Progress => "running",
            Self::Success => "completed",
            Self::Failed => "failed",
        }
    }
}

/// Minimal decoded payload of a `session.tool.*` streaming event.
///
/// Raw tool input, arguments, commands, progress details, and error messages
/// are deliberately not decoded or stored; only the session, optional call ID
/// and name, and lifecycle status are exposed. `Debug` redacts the raw name
/// because payload fields are untrusted.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionToolEvent {
    /// Session ID.
    pub session_id: String,
    /// Assistant message ID, when reported.
    pub assistant_message_id: Option<String>,
    /// Tool call ID, when reported.
    pub tool_call_id: Option<String>,
    /// Tool name, when reported as a string field.
    pub name: Option<String>,
    /// Tool lifecycle status.
    pub status: ToolEventStatus,
}

impl fmt::Debug for SessionToolEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionToolEvent")
            .field("session_id", &self.session_id)
            .field("assistant_message_id", &self.assistant_message_id)
            .field("tool_call_id", &self.tool_call_id)
            .field(
                "name",
                &self
                    .name
                    .as_ref()
                    .map(|name| format!("<redacted {} bytes>", name.len())),
            )
            .field("status", &self.status)
            .finish()
    }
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

fn stream_data_object<'a>(
    event: &'a ServerEvent,
    expected_kind: &str,
    payload_name: &str,
) -> Result<&'a Map<String, Value>, OpencodeError> {
    if event.kind != expected_kind {
        return Err(OpencodeError::InvalidResponse(format!(
            "expected {expected_kind} event"
        )));
    }
    event.data.as_object().ok_or_else(|| {
        OpencodeError::InvalidResponse(format!("invalid {payload_name} event payload"))
    })
}

fn required_stream_session_id(
    data: &Map<String, Value>,
    payload_name: &str,
) -> Result<String, OpencodeError> {
    data.get("sessionID")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|session_id| !session_id.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| {
            OpencodeError::InvalidResponse(format!("invalid {payload_name} event payload"))
        })
}

fn optional_nonempty_string(data: &Map<String, Value>, key: &str) -> Option<String> {
    data.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty() && value.len() <= 256)
        .map(str::to_owned)
}

fn stream_ordinal(data: &Map<String, Value>) -> u64 {
    data.get("ordinal").and_then(Value::as_u64).unwrap_or(0)
}

/// Decodes a `session.text.started` event with minimal tolerant fields.
pub fn decode_session_text_started(
    event: &ServerEvent,
) -> Result<SessionTextStarted, OpencodeError> {
    let payload_name = "session.text.started";
    let data = stream_data_object(event, payload_name, payload_name)?;
    Ok(SessionTextStarted {
        session_id: required_stream_session_id(data, payload_name)?,
        assistant_message_id: optional_nonempty_string(data, "assistantMessageID"),
        ordinal: stream_ordinal(data),
    })
}

/// Decodes a `session.text.delta` event.
///
/// `sessionID` and string `delta` are required; optional fields tolerate
/// absent or differently typed values. Errors are static and never include
/// event text.
pub fn decode_session_text_delta(event: &ServerEvent) -> Result<SessionTextDelta, OpencodeError> {
    let payload_name = "session.text.delta";
    let data = stream_data_object(event, payload_name, payload_name)?;
    let session_id = required_stream_session_id(data, payload_name)?;
    let delta = data.get("delta").and_then(Value::as_str).ok_or_else(|| {
        OpencodeError::InvalidResponse(format!("invalid {payload_name} event payload"))
    })?;
    Ok(SessionTextDelta {
        session_id,
        assistant_message_id: optional_nonempty_string(data, "assistantMessageID"),
        ordinal: stream_ordinal(data),
        delta: delta.to_owned(),
    })
}

/// Decodes a `session.text.ended` event.
///
/// `sessionID` and string `text` are required; optional fields tolerate
/// absent or differently typed values. Errors are static and never include
/// event text.
pub fn decode_session_text_ended(event: &ServerEvent) -> Result<SessionTextEnded, OpencodeError> {
    let payload_name = "session.text.ended";
    let data = stream_data_object(event, payload_name, payload_name)?;
    let session_id = required_stream_session_id(data, payload_name)?;
    let text = data.get("text").and_then(Value::as_str).ok_or_else(|| {
        OpencodeError::InvalidResponse(format!("invalid {payload_name} event payload"))
    })?;
    Ok(SessionTextEnded {
        session_id,
        assistant_message_id: optional_nonempty_string(data, "assistantMessageID"),
        ordinal: stream_ordinal(data),
        text: text.to_owned(),
    })
}

fn tool_name_from_data(data: &Map<String, Value>) -> Option<String> {
    let raw = data
        .get("name")
        .and_then(Value::as_str)
        .or_else(|| data.get("toolName").and_then(Value::as_str))
        .or_else(|| data.get("tool").and_then(Value::as_str))
        .or_else(|| {
            data.get("tool")
                .and_then(Value::as_object)
                .and_then(|tool| tool.get("name"))
                .and_then(Value::as_str)
        })?;
    let raw = raw.trim();
    if raw.is_empty() || raw.len() > 128 {
        None
    } else {
        Some(raw.to_owned())
    }
}

/// Decodes a `session.tool.*` lifecycle event without exposing tool inputs,
/// arguments, commands, progress payloads, or error messages.
pub fn decode_session_tool_event(event: &ServerEvent) -> Result<SessionToolEvent, OpencodeError> {
    let status = match event.kind.as_str() {
        "session.tool.input.started" => ToolEventStatus::InputStarted,
        "session.tool.input.ended" => ToolEventStatus::InputEnded,
        "session.tool.called" => ToolEventStatus::Called,
        "session.tool.progress" => ToolEventStatus::Progress,
        "session.tool.success" => ToolEventStatus::Success,
        "session.tool.failed" => ToolEventStatus::Failed,
        _ => {
            return Err(OpencodeError::InvalidResponse(
                "expected session.tool event".to_owned(),
            ));
        }
    };
    let payload_name = "session.tool event";
    let data = stream_data_object(event, event.kind.as_str(), payload_name)?;
    Ok(SessionToolEvent {
        session_id: required_stream_session_id(data, payload_name)?,
        assistant_message_id: optional_nonempty_string(data, "assistantMessageID"),
        tool_call_id: optional_nonempty_string(data, "id"),
        name: tool_name_from_data(data),
        status,
    })
}
