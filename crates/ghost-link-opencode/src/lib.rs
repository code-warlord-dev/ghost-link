//! OpenCode HTTP/SSE adapter for GhostLink.
//!
//! Provides a thin, token-safe client for the OpenCode 2.7.0 server API:
//! loopback-only HTTP(S) base URL validation, Basic auth with username
//! `opencode` and a redacted password, strict JSON/version health checks,
//! session and prompt calls with client IDs and no automatic retries,
//! interrupts, permissions, forms, read endpoints for reconciliation session
//! messages, active sessions, pending permissions, and pending forms, and an
//! incremental SSE event stream.
//!
//! The daemon wires this adapter for dialogue, SSE events, and reconciliation;
//! the adapter is covered by contract tests from the Phase 0.2 sanitized
//! fixtures and local loopback mock-server tests.

mod client;
mod error;
mod sse;
mod types;

pub use client::{
    MAX_SESSION_LIST_LIMIT, MAX_TRANSCRIPTION_AUDIO_BYTES, OpencodeClient,
    TRANSCRIPTION_TIMEOUT_SECS,
};
pub use error::OpencodeError;
pub use sse::{EventStream, SseParser};
pub use types::{
    CreateSessionRequest, Delivery, FormCancelled, FormField, FormInfo, FormOption, FormReplied,
    FormState, InterruptResult, MAX_MODEL_INPUTS, MAX_MODEL_TYPE_CHARS, MAX_MODEL_VARIANTS,
    MAX_PROMPT_FILE_URI_BYTES, MAX_PROMPT_FILES, MAX_PROMPT_IMAGE_BYTES,
    MAX_SESSION_MESSAGE_CURSOR_BYTES, MAX_SESSION_MESSAGE_FILES, MAX_SESSION_MESSAGE_LIMIT,
    MessageContent, MessageError, MessageTime, ModelInfo, ModelRef, PINNED_OPENCODE_VERSION,
    PermissionDecision, PermissionReplied, PermissionRequest, PromptInboxItem, PromptInputFile,
    PromptRequest, RecordTime, SavedPermission, ServerEvent, ServerInfo, Session, SessionFile,
    SessionInfo, SessionLocation, SessionMessage, SessionMessageCursor, SessionMessageKind,
    SessionMessageOrder, SessionMessagePage, SessionTextDelta, SessionTextEnded,
    SessionTextStarted, SessionToolEvent, ToolEventStatus, assistant_text, decode_form_cancelled,
    decode_form_created, decode_form_replied, decode_permission_asked, decode_permission_replied,
    decode_session_text_delta, decode_session_text_ended, decode_session_text_started,
    decode_session_tool_event,
};
pub use url::Url;
