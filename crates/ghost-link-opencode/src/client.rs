//! Thin HTTP client for the OpenCode 2.7.0 server API.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Component, Path};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ghost_link_core::{
    ImageMime, MAX_TRANSCRIPT_CHARS, MAX_VOICE_ATTACHMENT_BYTES, Redacted, VOICE_MIME,
    has_ogg_opus_magic, is_safe_attachment_file_name, is_valid_model_id,
    is_valid_model_provider_id, is_valid_model_variant, is_valid_session_id,
};
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::redirect::Policy;
use reqwest::{Client, RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use url::{Host, Url};

use crate::error::OpencodeError;
use crate::sse::EventStream;
use crate::types::{
    CreateSessionRequest, FormInfo, InterruptResult, MAX_PROMPT_FILE_URI_BYTES, MAX_PROMPT_FILES,
    MAX_PROMPT_IMAGE_BYTES, MAX_SESSION_MESSAGE_CURSOR_BYTES, MAX_SESSION_MESSAGE_LIMIT, ModelInfo,
    ModelRef, PINNED_OPENCODE_VERSION, PermissionDecision, PermissionRequest, PromptInboxItem,
    PromptInputFile, PromptRequest, SavedPermission, ServerInfo, Session, SessionInfo,
    SessionMessage, SessionMessageCursor, SessionMessageKind, SessionMessageOrder,
    SessionMessagePage,
};

const USERNAME: &str = "opencode";
/// Timeout for the single-attempt experimental transcription request.
pub const TRANSCRIPTION_TIMEOUT_SECS: u64 = 60;
/// Maximum decoded voice duration cap for transcription input (10 MiB).
pub const MAX_TRANSCRIPTION_AUDIO_BYTES: u64 = MAX_VOICE_ATTACHMENT_BYTES;

/// Largest page size accepted by [`OpencodeClient::list_sessions`].
pub const MAX_SESSION_LIST_LIMIT: u32 = 50;

/// Thin async client for the local OpenCode 2.7.0 HTTP API.
///
/// The client only accepts a loopback HTTP(S) base URL with a root path, no
/// credentials, query, or fragment. It authenticates every request with Basic
/// auth using username `opencode` and a [`Redacted`] password; redirects are
/// disabled. Request errors are sanitized so `Display` and `Debug` never
/// include the password, Basic auth header, or request URL.
///
/// Methods perform a single HTTP attempt; the client never retries or replays
/// prompts automatically. The event stream is volatile and does not reconnect
/// on its own.
pub struct OpencodeClient {
    base_url: Url,
    password: Redacted<String>,
    request_timeout: Duration,
    http: Client,
    scrubber: Scrubber,
}

impl fmt::Debug for OpencodeClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpencodeClient")
            .field("password", &self.password)
            .field("request_timeout", &self.request_timeout)
            .finish_non_exhaustive()
    }
}

impl OpencodeClient {
    /// Creates a client for a loopback OpenCode server base URL.
    ///
    /// `base_url` must use HTTP or HTTPS with a loopback host (`localhost`,
    /// `127.0.0.0/8`, or `::1`), a root path `/`, and no credentials, query, or
    /// fragment. `request_timeout` applies to regular HTTP requests and is also
    /// used as the connect timeout; it must be greater than zero. The SSE
    /// stream has no overall request timeout.
    pub fn new(
        base_url: Url,
        password: Redacted<String>,
        request_timeout: Duration,
    ) -> Result<Self, OpencodeError> {
        validate_base_url(&base_url)?;
        if request_timeout.is_zero() {
            return Err(OpencodeError::InvalidTimeout);
        }
        let scrubber = Scrubber::new(password.clone(), &base_url);
        let http = Client::builder()
            .redirect(Policy::none())
            .connect_timeout(request_timeout)
            .build()
            .map_err(|error| scrubber.transport(error))?;
        Ok(Self {
            base_url,
            password,
            request_timeout,
            http,
            scrubber,
        })
    }

    /// Calls `GET /api/info`, validates the JSON content type, and requires the
    /// pinned OpenCode version.
    ///
    /// HTML or other non-JSON responses, even with HTTP 200, are rejected.
    pub async fn health(&self) -> Result<ServerInfo, OpencodeError> {
        let url = self.endpoint_url(&["api", "info"], &[])?;
        let request = self.auth(self.http.get(url)).timeout(self.request_timeout);
        let response = request
            .send()
            .await
            .map_err(|error| self.scrubber.transport(error))?;
        let status = response.status();
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        let bytes = response
            .bytes()
            .await
            .map_err(|error| self.scrubber.transport(error))?;

        if !status.is_success() {
            return Err(parse_api_error(status, &bytes, &self.scrubber));
        }
        if !content_type.as_deref().is_some_and(is_json_media_type) {
            return Err(OpencodeError::InvalidResponse(format!(
                "GET /api/info returned a non-JSON response (HTTP {})",
                status.as_u16()
            )));
        }
        let info: ServerInfo = serde_json::from_slice(&bytes).map_err(|_| {
            OpencodeError::InvalidResponse(format!(
                "GET /api/info returned malformed JSON (HTTP {})",
                status.as_u16()
            ))
        })?;
        if info.version != PINNED_OPENCODE_VERSION {
            return Err(OpencodeError::VersionMismatch {
                expected: PINNED_OPENCODE_VERSION.to_owned(),
                actual: self.scrubber.scrub(&info.version),
            });
        }
        Ok(info)
    }

    /// Creates a session with `POST /api/session`.
    ///
    /// Supplying a client `id` makes the call idempotent on OpenCode; the
    /// client only sends the provided value and never retries. The session
    /// location directory must be a non-root absolute path.
    pub async fn create_session(
        &self,
        request: &CreateSessionRequest,
    ) -> Result<Session, OpencodeError> {
        let directory = validate_directory(&request.location.directory)?;
        let url = self.endpoint_url(&["api", "session"], &[])?;
        let result: Result<DataEnvelope<SessionInfo>, OpencodeError> = self
            .send_json(self.auth(self.http.post(url)).json(request))
            .await;
        match result {
            Ok(envelope) => {
                if envelope.data.id.trim().is_empty() {
                    return Err(OpencodeError::InvalidResponse(
                        "POST /api/session returned a session with an empty id".to_owned(),
                    ));
                }
                Ok(envelope.data)
            }
            Err(error) => Err(scrub_directory_from_error(error, directory)),
        }
    }

    /// Lists recent root sessions for a trusted project directory with
    /// `GET /api/session?directory=...&limit=...&order=desc&parentID=null`.
    ///
    /// `directory` must be a non-root absolute UTF-8 path without `..`
    /// components; it is sent with URL query encoding exactly as provided and
    /// never canonicalized. `limit` must be between 1 and
    /// [`MAX_SESSION_LIST_LIMIT`]. Every returned session must have a non-empty
    /// ID. This performs exactly one HTTP request and never retries.
    pub async fn list_sessions(
        &self,
        directory: &Path,
        limit: u32,
    ) -> Result<Vec<SessionInfo>, OpencodeError> {
        let directory = validate_directory(directory)?;
        if limit == 0 || limit > MAX_SESSION_LIST_LIMIT {
            return Err(OpencodeError::InvalidRequest(format!(
                "limit must be between 1 and {MAX_SESSION_LIST_LIMIT}"
            )));
        }
        let limit_text = limit.to_string();
        let query = [
            ("directory", directory),
            ("limit", limit_text.as_str()),
            ("order", "desc"),
            ("parentID", "null"),
        ];
        let url = self.endpoint_url(&["api", "session"], &query)?;
        let result: Result<SessionListEnvelope, OpencodeError> =
            self.send_json(self.auth(self.http.get(url))).await;
        let envelope = match result {
            Ok(envelope) => envelope,
            Err(error) => return Err(scrub_directory_from_error(error, directory)),
        };
        if envelope
            .data
            .iter()
            .any(|session| session.id.trim().is_empty())
        {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/session returned a session with an empty id".to_owned(),
            ));
        }
        Ok(envelope.data)
    }

    /// Fetches one session with `GET /api/session/{id}`.
    ///
    /// `session_id` must be a safe path segment (ASCII alphanumeric, `_`, or
    /// `-`, at most 128 characters). Malformed responses, empty IDs, and a
    /// returned ID that does not match the request are rejected. This performs
    /// exactly one HTTP request and never retries.
    pub async fn get_session(&self, session_id: &str) -> Result<SessionInfo, OpencodeError> {
        ensure_safe_session_id(session_id)?;
        let url = self.endpoint_url(&["api", "session", session_id], &[])?;
        let envelope: DataEnvelope<SessionInfo> =
            self.send_json(self.auth(self.http.get(url))).await?;
        if envelope.data.id.trim().is_empty() {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/session/{id} returned a session with an empty id".to_owned(),
            ));
        }
        if envelope.data.id != session_id {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/session/{id} returned a mismatched session id".to_owned(),
            ));
        }
        Ok(envelope.data)
    }

    /// Lists chat models for a trusted project directory with
    /// `GET /api/model?location[directory]=...&types=chat`.
    ///
    /// `directory` must be a non-root absolute UTF-8 path without `..`
    /// components; it is sent with URL query encoding exactly as provided and
    /// never canonicalized. Every returned model must carry safe, bounded,
    /// non-empty catalog ID, model ID, and provider ID. Unknown metadata fields
    /// are ignored. This performs exactly one HTTP request and never retries.
    pub async fn list_models(&self, directory: &Path) -> Result<Vec<ModelInfo>, OpencodeError> {
        let directory = validate_directory(directory)?;
        let query = [("location[directory]", directory), ("types", "chat")];
        let url = self.endpoint_url(&["api", "model"], &query)?;
        let result: Result<ModelListEnvelope, OpencodeError> =
            self.send_json(self.auth(self.http.get(url))).await;
        let envelope = match result {
            Ok(envelope) => envelope,
            Err(error) => return Err(scrub_directory_from_error(error, directory)),
        };
        if envelope.data.iter().any(|model| {
            !is_valid_model_id(&model.id)
                || !is_valid_model_id(&model.model_id)
                || !is_valid_model_provider_id(&model.provider_id)
        }) {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/model returned a model with an invalid id or provider".to_owned(),
            ));
        }
        Ok(envelope.data)
    }

    /// Validates that `model` is an enabled, audio-capable chat or
    /// transcription model in the location-scoped catalog for `directory`.
    ///
    /// Uses the same `GET /api/model?location[directory]=...&types=chat`
    /// request as [`Self::list_models`] and performs one HTTP attempt with no
    /// retries. Invalid refs, disabled/missing/non-audio/wrong-type models,
    /// HTTP/network failures, and malformed catalogs fail safe with `false`.
    pub async fn validate_transcription_model(&self, directory: &Path, model: &ModelRef) -> bool {
        if model.variant.is_some() || validate_model_ref(model).is_err() {
            return false;
        }
        let Ok(models) = self.list_models(directory).await else {
            return false;
        };
        models.iter().any(|candidate| {
            candidate.provider_id == model.provider_id
                && candidate.model_id == model.id
                && candidate.enabled != Some(false)
                && candidate.is_chat_or_transcription_type()
                && candidate.supports_audio_input()
        })
    }

    /// Transcribes one validated Ogg/Opus voice payload with the experimental
    /// OpenCode transcription endpoint.
    ///
    /// The model reference must be a plain validated `provider/model` (no
    /// variant). The payload must be non-empty, at most 10 MiB, and match the
    /// Ogg/Opus magic check (`OggS` plus `OpusHead` within the first 64 bytes).
    /// The request body is `{"model":{"providerID":...,"id":...},"audio":
    /// {"data":"<base64>","mime":"audio/ogg","name":"voice.ogg"}}` sent to
    /// `POST /api/experimental/generate/transcription`. It performs exactly
    /// one HTTP attempt with a bounded timeout and no retries. The response
    /// must contain `{data:{text,...}}`; the text is trimmed and must be
    /// non-empty and at most 20,000 characters. Request bytes, base64, and
    /// response text are never included in errors or `Debug` output.
    pub async fn transcribe_audio(
        &self,
        model: &ModelRef,
        audio: &[u8],
    ) -> Result<String, OpencodeError> {
        if model.variant.is_some() {
            return Err(OpencodeError::InvalidRequest(
                "transcription model must not include a variant".to_owned(),
            ));
        }
        validate_model_ref(model)?;
        if audio.is_empty() {
            return Err(OpencodeError::InvalidRequest(
                "voice audio must not be empty".to_owned(),
            ));
        }
        if u64::try_from(audio.len()).unwrap_or(u64::MAX) > MAX_TRANSCRIPTION_AUDIO_BYTES {
            return Err(OpencodeError::InvalidRequest(
                "voice audio exceeds the size limit".to_owned(),
            ));
        }
        if !has_ogg_opus_magic(audio) {
            return Err(OpencodeError::InvalidRequest(
                "voice audio must be an Ogg/Opus stream".to_owned(),
            ));
        }
        let data = STANDARD.encode(audio);
        if data.is_empty() {
            return Err(OpencodeError::InvalidRequest(
                "voice audio base64 payload must not be empty".to_owned(),
            ));
        }
        let request = TranscriptionRequest {
            model: TranscriptionModelRef {
                provider_id: &model.provider_id,
                id: &model.id,
            },
            audio: TranscriptionAudio {
                data: &data,
                mime: VOICE_MIME,
                name: TRANSCRIPTION_AUDIO_NAME,
            },
        };
        let url = self.endpoint_url(&["api", "experimental", "generate", "transcription"], &[])?;
        let result: Result<TranscriptionEnvelope, OpencodeError> = self
            .send_json_with_timeout(
                self.auth(self.http.post(url)).json(&request),
                Duration::from_secs(TRANSCRIPTION_TIMEOUT_SECS),
            )
            .await;
        let envelope =
            result.map_err(|error| scrub_transcription_from_error(error, model, &data))?;
        let text = envelope.data.text.trim();
        if text.is_empty() {
            return Err(OpencodeError::InvalidResponse(
                "transcription result is empty".to_owned(),
            ));
        }
        if text.chars().count() > MAX_TRANSCRIPT_CHARS {
            return Err(OpencodeError::InvalidResponse(
                "transcription result exceeds the character limit".to_owned(),
            ));
        }
        Ok(text.to_owned())
    }

    /// Sets the model for a session with `POST /api/session/{id}/model`.
    ///
    /// The request body is `{"model":{"id":...,"providerID":...}}` with an
    /// optional `variant`. The session ID, model ID, provider ID, and optional
    /// variant are validated before any network call; OpenCode must answer
    /// `204 No Content`. API errors are scrubbed of the model values and
    /// credentials. This performs exactly one HTTP request and never retries.
    pub async fn set_session_model(
        &self,
        session_id: &str,
        model: &ModelRef,
    ) -> Result<(), OpencodeError> {
        ensure_safe_session_id(session_id)?;
        validate_model_ref(model)?;
        let url = self.endpoint_url(&["api", "session", session_id, "model"], &[])?;
        #[derive(Serialize)]
        struct SetModelRequest<'a> {
            model: &'a ModelRef,
        }
        let body = SetModelRequest { model };
        self.send_no_content(self.auth(self.http.post(url)).json(&body))
            .await
            .map_err(|error| scrub_model_from_error(error, model))
    }

    /// Lists a session's messages with `GET /api/session/{id}/message`.
    ///
    /// Returns one default page in the order reported by OpenCode (newest
    /// first). Every message must have a non-empty ID. This performs exactly
    /// one HTTP request and never retries.
    pub async fn session_messages(
        &self,
        session_id: &str,
    ) -> Result<Vec<SessionMessage>, OpencodeError> {
        ensure_safe_session_id(session_id)?;
        let url = self.endpoint_url(&["api", "session", session_id, "message"], &[])?;
        let envelope: SessionMessagesEnvelope =
            self.send_json(self.auth(self.http.get(url))).await?;
        validate_session_message_ids(&envelope.data)?;
        Ok(envelope.data)
    }

    /// Lists one bounded page of session messages with
    /// `GET /api/session/{id}/message?limit=...` plus either `order=...` for
    /// the first page or an opaque `cursor` for a following page, and optional
    /// `type=user|assistant`.
    ///
    /// `limit` must be between 1 and [`MAX_SESSION_MESSAGE_LIMIT`] (200). The
    /// cursor is an opaque non-whitespace value up to
    /// [`MAX_SESSION_MESSAGE_CURSOR_BYTES`] bytes; returned cursors are
    /// validated the same way before being exposed. `order` is required for
    /// the first page and is omitted when `cursor` is present because OpenCode
    /// rejects combining cursor with order and infers order from the cursor.
    /// When following a cursor, pass the same optional `type` filter used for
    /// the first page (OpenCode documents that type must not change across a
    /// cursor chain). Every message must have a non-empty ID. This performs
    /// exactly one HTTP request and never retries.
    pub async fn session_messages_page(
        &self,
        session_id: &str,
        limit: u32,
        order: SessionMessageOrder,
        kind: Option<SessionMessageKind>,
        cursor: Option<&str>,
    ) -> Result<SessionMessagePage, OpencodeError> {
        ensure_safe_session_id(session_id)?;
        if limit == 0 || limit > MAX_SESSION_MESSAGE_LIMIT {
            return Err(OpencodeError::InvalidRequest(format!(
                "message limit must be between 1 and {MAX_SESSION_MESSAGE_LIMIT}"
            )));
        }
        if let Some(cursor) = cursor
            && !is_valid_message_cursor(cursor)
        {
            return Err(OpencodeError::InvalidRequest(
                "message cursor is invalid".to_owned(),
            ));
        }
        let limit_text = limit.to_string();
        let mut query: Vec<(&str, &str)> = Vec::with_capacity(4);
        query.push(("limit", limit_text.as_str()));
        if let Some(cursor) = cursor {
            query.push(("cursor", cursor));
        } else {
            query.push(("order", order.as_str()));
        }
        if let Some(kind) = kind {
            query.push(("type", kind.as_str()));
        }
        let url = self.endpoint_url(&["api", "session", session_id, "message"], &query)?;
        let envelope: SessionMessagePageEnvelope =
            self.send_json(self.auth(self.http.get(url))).await?;
        validate_session_message_ids(&envelope.data)?;
        let raw_cursor = envelope.cursor.unwrap_or_default();
        let previous = normalize_server_cursor(raw_cursor.previous)?;
        let next = normalize_server_cursor(raw_cursor.next)?;
        Ok(SessionMessagePage {
            messages: envelope.data,
            cursor: SessionMessageCursor { previous, next },
        })
    }

    /// Lists pending permission requests for a session with
    /// `GET /api/session/{id}/permission`.
    ///
    /// Returns the `data` array of `Permission.Request` objects. Every entry
    /// must have a non-empty request ID and match the requested session ID;
    /// unknown optional fields are ignored. This performs exactly one HTTP
    /// request and never retries.
    pub async fn session_permissions(
        &self,
        session_id: &str,
    ) -> Result<Vec<PermissionRequest>, OpencodeError> {
        ensure_safe_session_id(session_id)?;
        let url = self.endpoint_url(&["api", "session", session_id, "permission"], &[])?;
        let result: Result<DataEnvelope<Vec<PermissionRequest>>, OpencodeError> =
            self.send_json(self.auth(self.http.get(url))).await;
        let envelope = result.map_err(|error| scrub_strings_from_error(error, &[session_id]))?;
        if envelope
            .data
            .iter()
            .any(|request| request.id.trim().is_empty())
        {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/session/{id}/permission returned a request with an empty id".to_owned(),
            ));
        }
        if envelope
            .data
            .iter()
            .any(|request| request.session_id != session_id)
        {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/session/{id}/permission returned a mismatched session id".to_owned(),
            ));
        }
        Ok(envelope.data)
    }

    /// Lists pending forms for a session with `GET /api/session/{id}/form`.
    ///
    /// Returns the `data` array of `Form.Info` objects. Every entry must have a
    /// safe non-empty form ID and match the requested session ID. Unknown
    /// fields and an absent or present optional `state` are tolerated. This
    /// performs exactly one HTTP request and never retries.
    pub async fn session_forms(&self, session_id: &str) -> Result<Vec<FormInfo>, OpencodeError> {
        ensure_safe_session_id(session_id)?;
        let url = self.endpoint_url(&["api", "session", session_id, "form"], &[])?;
        let result: Result<DataEnvelope<Vec<FormInfo>>, OpencodeError> =
            self.send_json(self.auth(self.http.get(url))).await;
        let envelope = result.map_err(|error| scrub_strings_from_error(error, &[session_id]))?;
        if envelope
            .data
            .iter()
            .any(|form| !is_valid_session_id(&form.id))
        {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/session/{id}/form returned a form with an invalid id".to_owned(),
            ));
        }
        if envelope
            .data
            .iter()
            .any(|form| form.session_id != session_id)
        {
            return Err(OpencodeError::InvalidResponse(
                "GET /api/session/{id}/form returned a mismatched session id".to_owned(),
            ));
        }
        Ok(envelope.data)
    }

    /// Lists session IDs whose agent is running via `GET /api/session/active`.
    ///
    /// OpenCode returns `{"data":{}}` when idle and a map of session IDs to
    /// `{"type":"running"}` while runs are active. IDs are returned in sorted
    /// order. This performs exactly one HTTP request and never retries.
    pub async fn active_sessions(&self) -> Result<Vec<String>, OpencodeError> {
        let url = self.endpoint_url(&["api", "session", "active"], &[])?;
        let envelope: ActiveSessionsEnvelope =
            self.send_json(self.auth(self.http.get(url))).await?;
        let mut sessions = Vec::with_capacity(envelope.data.len());
        for (session_id, state) in envelope.data {
            if session_id.trim().is_empty() {
                return Err(OpencodeError::InvalidResponse(
                    "GET /api/session/active returned an empty session id".to_owned(),
                ));
            }
            if state.kind != "running" {
                return Err(OpencodeError::InvalidResponse(
                    "GET /api/session/active returned an unsupported session state".to_owned(),
                ));
            }
            sessions.push(session_id);
        }
        Ok(sessions)
    }

    /// Sends a prompt with `POST /api/session/{id}/prompt` and returns the
    /// inbox item accepted by OpenCode.
    ///
    /// Optional inline image files are validated before any network call:
    /// each `uri` must be a bounded `data:image/{jpeg,png,webp};base64,...`
    /// URL whose decoded bytes are non-empty, at most 10 MiB, and match the
    /// declared MIME by magic bytes; an optional `name` must be a safe simple
    /// filename. Text-only prompts keep the same JSON body shape (`files` is
    /// omitted when empty). This performs exactly one HTTP request: no
    /// automatic retries or prompt replay happen inside the adapter. Error
    /// messages are scrubbed of the prompt text and file URIs/names.
    pub async fn prompt(
        &self,
        session_id: &str,
        request: &PromptRequest,
    ) -> Result<PromptInboxItem, OpencodeError> {
        ensure_safe_session_id(session_id)?;
        validate_prompt_request(request)?;
        let url = self.endpoint_url(&["api", "session", session_id, "prompt"], &[])?;
        let result: Result<DataEnvelope<PromptInboxItem>, OpencodeError> = self
            .send_json(self.auth(self.http.post(url)).json(request))
            .await;
        let envelope = result.map_err(|error| scrub_prompt_from_error(error, request))?;
        Ok(envelope.data)
    }

    /// Interrupts the active execution with
    /// `POST /api/session/{id}/interrupt?resume=true|false`.
    pub async fn interrupt(
        &self,
        session_id: &str,
        resume: bool,
    ) -> Result<InterruptResult, OpencodeError> {
        ensure_safe_session_id(session_id)?;
        let resume_value = if resume { "true" } else { "false" };
        let url = self.endpoint_url(
            &["api", "session", session_id, "interrupt"],
            &[("resume", resume_value)],
        )?;
        self.send_json(self.auth(self.http.post(url))).await
    }

    /// Replies to a permission request with
    /// `POST /api/session/{id}/permission/{requestID}/reply`.
    ///
    /// `reject` also cancels other pending permissions in the session; callers
    /// must reflect that wider effect in their own state.
    pub async fn reply_permission(
        &self,
        session_id: &str,
        request_id: &str,
        decision: PermissionDecision,
    ) -> Result<(), OpencodeError> {
        ensure_safe_session_id(session_id)?;
        ensure_non_empty("request_id", request_id)?;
        let url = self.endpoint_url(
            &[
                "api",
                "session",
                session_id,
                "permission",
                request_id,
                "reply",
            ],
            &[],
        )?;
        #[derive(Serialize)]
        struct PermissionReplyRequest {
            decision: PermissionDecision,
        }
        let body = PermissionReplyRequest { decision };
        self.send_no_content(self.auth(self.http.post(url)).json(&body))
            .await
    }

    /// Lists saved permission rules for a project with
    /// `GET /api/permission/saved?location[directory]=...`.
    pub async fn saved_permissions(
        &self,
        directory: &Path,
    ) -> Result<Vec<SavedPermission>, OpencodeError> {
        let directory = directory.to_str().ok_or_else(|| {
            OpencodeError::InvalidRequest("directory must be valid UTF-8".to_owned())
        })?;
        let url = self.endpoint_url(
            &["api", "permission", "saved"],
            &[("location[directory]", directory)],
        )?;
        let envelope: DataEnvelope<Vec<SavedPermission>> =
            self.send_json(self.auth(self.http.get(url))).await?;
        Ok(envelope.data)
    }

    /// Deletes a saved permission rule with
    /// `DELETE /api/permission/saved/{id}`.
    pub async fn delete_saved_permission(&self, permission_id: &str) -> Result<(), OpencodeError> {
        ensure_non_empty("permission_id", permission_id)?;
        let url = self.endpoint_url(&["api", "permission", "saved", permission_id], &[])?;
        self.send_no_content(self.auth(self.http.delete(url))).await
    }

    /// Replies to a form with `POST /api/session/{id}/form/{formID}/reply`.
    pub async fn reply_form(
        &self,
        session_id: &str,
        form_id: &str,
        answer: &Value,
    ) -> Result<(), OpencodeError> {
        ensure_safe_session_id(session_id)?;
        ensure_non_empty("form_id", form_id)?;
        let url = self.endpoint_url(
            &["api", "session", session_id, "form", form_id, "reply"],
            &[],
        )?;
        #[derive(Serialize)]
        struct FormReplyRequest<'a> {
            answer: &'a Value,
        }
        let body = FormReplyRequest { answer };
        self.send_no_content(self.auth(self.http.post(url)).json(&body))
            .await
    }

    /// Cancels a form with `DELETE /api/session/{id}/form/{formID}` and an
    /// optional URL-encoded `message` query parameter.
    pub async fn cancel_form(
        &self,
        session_id: &str,
        form_id: &str,
        message: Option<&str>,
    ) -> Result<(), OpencodeError> {
        ensure_safe_session_id(session_id)?;
        ensure_non_empty("form_id", form_id)?;
        let url = match message {
            Some(message) => self.endpoint_url(
                &["api", "session", session_id, "form", form_id],
                &[("message", message)],
            )?,
            None => self.endpoint_url(&["api", "session", session_id, "form", form_id], &[])?,
        };
        self.send_no_content(self.auth(self.http.delete(url))).await
    }

    /// Opens the volatile SSE stream at `GET /api/event`.
    ///
    /// The request uses Basic auth and `Accept: text/event-stream` and has no
    /// overall timeout. The returned [`EventStream`] yields parsed
    /// [`ServerEvent`] values; it does not reconnect or replay missed events.
    pub async fn event_stream(&self) -> Result<EventStream, OpencodeError> {
        let url = self.endpoint_url(&["api", "event"], &[])?;
        let response = self
            .auth(self.http.get(url).header(ACCEPT, "text/event-stream"))
            .send()
            .await
            .map_err(|error| self.scrubber.transport(error))?;
        let status = response.status();
        if !status.is_success() {
            let bytes = response
                .bytes()
                .await
                .map_err(|error| self.scrubber.transport(error))?;
            return Err(parse_api_error(status, &bytes, &self.scrubber));
        }
        let content_type = response
            .headers()
            .get(CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        if !content_type.as_deref().is_some_and(is_sse_media_type) {
            return Err(OpencodeError::InvalidResponse(format!(
                "GET /api/event returned a non-SSE response (HTTP {})",
                status.as_u16()
            )));
        }
        Ok(EventStream::new(response, self.scrubber.clone()))
    }

    fn auth(&self, builder: RequestBuilder) -> RequestBuilder {
        builder.basic_auth(USERNAME, Some(self.password.expose_secret()))
    }

    fn endpoint_url(
        &self,
        segments: &[&str],
        query: &[(&str, &str)],
    ) -> Result<Url, OpencodeError> {
        if segments.iter().any(|segment| segment.is_empty()) {
            return Err(OpencodeError::InvalidRequest(
                "path identifier must not be empty".to_owned(),
            ));
        }
        let mut url = self.base_url.clone();
        {
            let mut path = url
                .path_segments_mut()
                .map_err(|_| OpencodeError::InvalidBaseUrl)?;
            path.clear();
            path.extend(segments.iter().copied());
        }
        if !query.is_empty() {
            let mut pairs = url.query_pairs_mut();
            for (name, value) in query {
                pairs.append_pair(name, value);
            }
        }
        Ok(url)
    }

    async fn send_json<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
    ) -> Result<T, OpencodeError> {
        self.send_json_with_timeout(request, self.request_timeout)
            .await
    }

    async fn send_json_with_timeout<T: DeserializeOwned>(
        &self,
        request: RequestBuilder,
        timeout: Duration,
    ) -> Result<T, OpencodeError> {
        let response = request
            .timeout(timeout)
            .send()
            .await
            .map_err(|error| self.scrubber.transport(error))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| self.scrubber.transport(error))?;
        if !status.is_success() {
            return Err(parse_api_error(status, &bytes, &self.scrubber));
        }
        serde_json::from_slice(&bytes).map_err(|_| {
            OpencodeError::InvalidResponse(format!(
                "expected JSON response (HTTP {})",
                status.as_u16()
            ))
        })
    }

    async fn send_no_content(&self, request: RequestBuilder) -> Result<(), OpencodeError> {
        let response = request
            .timeout(self.request_timeout)
            .send()
            .await
            .map_err(|error| self.scrubber.transport(error))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| self.scrubber.transport(error))?;
        if status == StatusCode::NO_CONTENT {
            return Ok(());
        }
        if !status.is_success() {
            return Err(parse_api_error(status, &bytes, &self.scrubber));
        }
        Err(OpencodeError::InvalidResponse(format!(
            "expected HTTP 204 No Content, got HTTP {}",
            status.as_u16()
        )))
    }
}

#[derive(Debug, Deserialize)]
struct DataEnvelope<T> {
    data: T,
}

const TRANSCRIPTION_AUDIO_NAME: &str = "voice.ogg";

struct TranscriptionModelRef<'a> {
    provider_id: &'a str,
    id: &'a str,
}

impl fmt::Debug for TranscriptionModelRef<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TranscriptionModelRef")
            .field("provider_id", &"[REDACTED]")
            .field("id", &"[REDACTED]")
            .finish()
    }
}

impl Serialize for TranscriptionModelRef<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct Wire<'a> {
            #[serde(rename = "providerID")]
            provider_id: &'a str,
            id: &'a str,
        }
        Wire {
            provider_id: self.provider_id,
            id: self.id,
        }
        .serialize(serializer)
    }
}

struct TranscriptionAudio<'a> {
    data: &'a str,
    mime: &'static str,
    name: &'static str,
}

impl fmt::Debug for TranscriptionAudio<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TranscriptionAudio")
            .field("data", &"[REDACTED]")
            .field("mime", &self.mime)
            .field("name", &"[REDACTED]")
            .finish()
    }
}

impl Serialize for TranscriptionAudio<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct Wire<'a> {
            data: &'a str,
            mime: &'a str,
            name: &'a str,
        }
        Wire {
            data: self.data,
            mime: self.mime,
            name: self.name,
        }
        .serialize(serializer)
    }
}

struct TranscriptionRequest<'a> {
    model: TranscriptionModelRef<'a>,
    audio: TranscriptionAudio<'a>,
}

impl fmt::Debug for TranscriptionRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TranscriptionRequest")
            .field("model", &self.model)
            .field("audio", &self.audio)
            .finish()
    }
}

impl Serialize for TranscriptionRequest<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        #[derive(Serialize)]
        struct Wire<'a> {
            model: &'a TranscriptionModelRef<'a>,
            audio: &'a TranscriptionAudio<'a>,
        }
        Wire {
            model: &self.model,
            audio: &self.audio,
        }
        .serialize(serializer)
    }
}

#[derive(Deserialize)]
struct TranscriptionEnvelope {
    data: TranscriptionData,
}

#[derive(Deserialize)]
struct TranscriptionData {
    text: String,
}

impl fmt::Debug for TranscriptionData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TranscriptionData")
            .field("text", &"[REDACTED]")
            .finish()
    }
}

impl fmt::Debug for TranscriptionEnvelope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TranscriptionEnvelope")
            .field("data", &self.data)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct SessionListEnvelope {
    data: Vec<SessionInfo>,
}

/// Response body of `GET /api/model`: `{location, data: [Model.Info]}`.
/// `location` is optional response metadata and is ignored.
#[derive(Debug, Deserialize)]
struct ModelListEnvelope {
    data: Vec<ModelInfo>,
}

#[derive(Debug, Deserialize)]
struct SessionMessagesEnvelope {
    data: Vec<SessionMessage>,
}

#[derive(Debug, Deserialize)]
struct SessionMessagePageEnvelope {
    data: Vec<SessionMessage>,
    #[serde(default)]
    cursor: Option<SessionMessageCursor>,
}

fn validate_session_message_ids(messages: &[SessionMessage]) -> Result<(), OpencodeError> {
    if messages.iter().any(|message| message.id.trim().is_empty()) {
        return Err(OpencodeError::InvalidResponse(
            "GET /api/session/{id}/message returned a message with an empty id".to_owned(),
        ));
    }
    Ok(())
}

fn is_valid_message_cursor(cursor: &str) -> bool {
    !cursor.is_empty()
        && cursor.len() <= MAX_SESSION_MESSAGE_CURSOR_BYTES
        && !cursor
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
}

fn normalize_server_cursor(cursor: Option<String>) -> Result<Option<String>, OpencodeError> {
    match cursor {
        None => Ok(None),
        Some(cursor) if cursor.is_empty() => Ok(None),
        Some(cursor) if is_valid_message_cursor(&cursor) => Ok(Some(cursor)),
        Some(_) => Err(OpencodeError::InvalidResponse(
            "GET /api/session/{id}/message returned an invalid cursor".to_owned(),
        )),
    }
}

#[derive(Debug, Deserialize)]
struct ActiveSessionsEnvelope {
    data: BTreeMap<String, ActiveSessionState>,
}

#[derive(Debug, Deserialize)]
struct ActiveSessionState {
    #[serde(rename = "type")]
    kind: String,
}

/// Removes the configured base URL, password, and Basic auth header value from text.
#[derive(Clone)]
pub(crate) struct Scrubber {
    password: Redacted<String>,
    base_url: String,
}

impl Scrubber {
    fn new(password: Redacted<String>, base_url: &Url) -> Self {
        Self {
            password,
            base_url: base_url.as_str().trim_end_matches('/').to_owned(),
        }
    }

    fn scrub(&self, text: &str) -> String {
        let mut result = text.to_owned();
        if !self.base_url.is_empty() {
            result = result.replace(&self.base_url, "[REDACTED]");
        }
        let password = self.password.expose_secret();
        if password.is_empty() {
            return result;
        }
        let pair = format!("{USERNAME}:{password}");
        let encoded = STANDARD.encode(&pair);
        result = result.replace(&pair, "[REDACTED]");
        result = result.replace(&encoded, "[REDACTED]");
        result = result.replace(password, "[REDACTED]");
        result
    }

    pub(crate) fn transport(&self, error: reqwest::Error) -> OpencodeError {
        OpencodeError::Transport(self.scrub(&error.without_url().to_string()))
    }
}

fn validate_base_url(url: &Url) -> Result<(), OpencodeError> {
    let scheme_ok = matches!(url.scheme(), "http" | "https");
    let host_ok = url.host().is_some_and(host_is_loopback);
    let no_credentials = url.username().is_empty() && url.password().is_none();
    let root_path = url.path() == "/";
    let no_query_or_fragment = url.query().is_none() && url.fragment().is_none();
    if scheme_ok && host_ok && no_credentials && root_path && no_query_or_fragment {
        Ok(())
    } else {
        Err(OpencodeError::InvalidBaseUrl)
    }
}

fn host_is_loopback(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    }
}

fn ensure_non_empty(field: &'static str, value: &str) -> Result<(), OpencodeError> {
    if value.is_empty() {
        Err(OpencodeError::InvalidRequest(format!(
            "{field} must not be empty"
        )))
    } else {
        Ok(())
    }
}

fn ensure_safe_session_id(session_id: &str) -> Result<(), OpencodeError> {
    if session_id.is_empty() {
        return Err(OpencodeError::InvalidRequest(
            "session_id must not be empty".to_owned(),
        ));
    }
    if !is_valid_session_id(session_id) {
        return Err(OpencodeError::InvalidRequest(
            "session_id must be a safe path segment".to_owned(),
        ));
    }
    Ok(())
}

fn validate_directory(directory: &Path) -> Result<&str, OpencodeError> {
    let value = directory
        .to_str()
        .ok_or_else(|| OpencodeError::InvalidRequest("directory must be valid UTF-8".to_owned()))?;
    let only_root = {
        let mut components = directory.components();
        matches!(components.next(), Some(Component::RootDir)) && components.next().is_none()
    };
    if value.is_empty()
        || !directory.is_absolute()
        || only_root
        || directory
            .components()
            .any(|component| matches!(component, Component::ParentDir))
    {
        return Err(OpencodeError::InvalidRequest(
            "directory must be a non-root absolute path".to_owned(),
        ));
    }
    if value.chars().any(char::is_control) {
        return Err(OpencodeError::InvalidRequest(
            "directory must not contain control characters".to_owned(),
        ));
    }
    Ok(value)
}

fn validate_prompt_request(request: &PromptRequest) -> Result<(), OpencodeError> {
    if request.files.len() > MAX_PROMPT_FILES {
        return Err(OpencodeError::InvalidRequest(format!(
            "prompt accepts at most {MAX_PROMPT_FILES} files"
        )));
    }
    for file in &request.files {
        validate_prompt_file(file)?;
    }
    Ok(())
}

fn validate_prompt_file(file: &PromptInputFile) -> Result<(), OpencodeError> {
    if file.uri.is_empty() || file.uri.len() > MAX_PROMPT_FILE_URI_BYTES {
        return Err(OpencodeError::InvalidRequest(
            "prompt file URI is empty or too large".to_owned(),
        ));
    }
    let Some(rest) = file.uri.strip_prefix("data:") else {
        return Err(OpencodeError::InvalidRequest(
            "prompt file URI must be an inline data URL".to_owned(),
        ));
    };
    let Some((metadata, payload)) = rest.split_once(',') else {
        return Err(OpencodeError::InvalidRequest(
            "prompt file data URL is malformed".to_owned(),
        ));
    };
    let Some(mime_text) = metadata.strip_suffix(";base64") else {
        return Err(OpencodeError::InvalidRequest(
            "prompt file data URL must be base64-encoded".to_owned(),
        ));
    };
    let Some(mime) = ImageMime::parse(mime_text) else {
        return Err(OpencodeError::InvalidRequest(
            "prompt file MIME type is not supported".to_owned(),
        ));
    };
    if payload.is_empty()
        || !payload
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='))
    {
        return Err(OpencodeError::InvalidRequest(
            "prompt file base64 payload is malformed".to_owned(),
        ));
    }
    let decoded = STANDARD.decode(payload).map_err(|_| {
        OpencodeError::InvalidRequest("prompt file base64 payload is malformed".to_owned())
    })?;
    if decoded.is_empty() {
        return Err(OpencodeError::InvalidRequest(
            "prompt file payload must not be empty".to_owned(),
        ));
    }
    if u64::try_from(decoded.len()).unwrap_or(u64::MAX) > MAX_PROMPT_IMAGE_BYTES {
        return Err(OpencodeError::InvalidRequest(
            "prompt file payload exceeds the size limit".to_owned(),
        ));
    }
    if !mime.matches_magic(&decoded) {
        return Err(OpencodeError::InvalidRequest(
            "prompt file content does not match its MIME type".to_owned(),
        ));
    }
    if let Some(name) = &file.name
        && !is_safe_attachment_file_name(name)
    {
        return Err(OpencodeError::InvalidRequest(
            "prompt file name is invalid".to_owned(),
        ));
    }
    Ok(())
}

fn scrub_prompt_from_error(error: OpencodeError, request: &PromptRequest) -> OpencodeError {
    let mut values: Vec<&str> = Vec::new();
    if !request.text.is_empty() {
        values.push(request.text.as_str());
    }
    for file in &request.files {
        values.push(file.uri.as_str());
        if let Some(payload) = file.uri.split_once(',').map(|(_, payload)| payload) {
            values.push(payload);
        }
        if let Some(name) = file.name.as_deref() {
            values.push(name);
        }
    }
    scrub_strings_from_error(error, &values)
}

fn validate_model_ref(model: &ModelRef) -> Result<(), OpencodeError> {
    if !is_valid_model_id(&model.id) {
        return Err(OpencodeError::InvalidRequest(
            "model id is invalid".to_owned(),
        ));
    }
    if !is_valid_model_provider_id(&model.provider_id) {
        return Err(OpencodeError::InvalidRequest(
            "model provider id is invalid".to_owned(),
        ));
    }
    if let Some(variant) = &model.variant
        && !is_valid_model_variant(variant)
    {
        return Err(OpencodeError::InvalidRequest(
            "model variant is invalid".to_owned(),
        ));
    }
    Ok(())
}

fn scrub_directory_from_error(error: OpencodeError, directory: &str) -> OpencodeError {
    scrub_strings_from_error(error, &[directory])
}

fn scrub_model_from_error(error: OpencodeError, model: &ModelRef) -> OpencodeError {
    let combined = format!("{}/{}", model.provider_id, model.id);
    let mut values = vec![
        model.id.as_str(),
        model.provider_id.as_str(),
        combined.as_str(),
    ];
    if let Some(variant) = &model.variant {
        values.push(variant.as_str());
    }
    scrub_strings_from_error(error, &values)
}

fn scrub_transcription_from_error(
    error: OpencodeError,
    model: &ModelRef,
    base64_payload: &str,
) -> OpencodeError {
    let combined = format!("{}/{}", model.provider_id, model.id);
    let data_url = format!("data:{VOICE_MIME};base64,{base64_payload}");
    let prefix = format!("data:{VOICE_MIME};base64,");
    let values = [
        model.id.as_str(),
        model.provider_id.as_str(),
        combined.as_str(),
        base64_payload,
        data_url.as_str(),
        prefix.as_str(),
        TRANSCRIPTION_AUDIO_NAME,
    ];
    scrub_uri_tokens_from_error(scrub_strings_from_error(error, &values))
}

/// Removes raw URI-like tokens from transcription API error fields.
fn scrub_uri_tokens_from_error(error: OpencodeError) -> OpencodeError {
    let scrub = |value: String| {
        let mut output = String::with_capacity(value.len());
        let mut rest = value.as_str();
        loop {
            let next = ["http://", "https://", "file://", "data:"]
                .iter()
                .filter_map(|prefix| rest.find(prefix))
                .min();
            let Some(index) = next else {
                output.push_str(rest);
                break;
            };
            output.push_str(&rest[..index]);
            let uri_start = &rest[index..];
            let end = uri_start
                .find(char::is_whitespace)
                .unwrap_or(uri_start.len());
            output.push_str("[REDACTED]");
            rest = &uri_start[end..];
        }
        output
    };
    match error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => OpencodeError::Api {
            status,
            tag: tag.map(scrub),
            message: message.map(scrub),
        },
        other => other,
    }
}

fn scrub_strings_from_error(error: OpencodeError, values: &[&str]) -> OpencodeError {
    match error {
        OpencodeError::Api {
            status,
            tag,
            message,
        } => {
            let scrub = |mut value: String| {
                for secret in values {
                    if !secret.is_empty() {
                        value = value.replace(secret, "[REDACTED]");
                    }
                }
                value
            };
            OpencodeError::Api {
                status,
                tag: tag.map(scrub),
                message: message.map(scrub),
            }
        }
        other => other,
    }
}

fn is_json_media_type(value: &str) -> bool {
    let media_type = value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    media_type == "application/json" || media_type.ends_with("+json")
}

fn is_sse_media_type(value: &str) -> bool {
    value
        .split(';')
        .next()
        .unwrap_or_default()
        .trim()
        .eq_ignore_ascii_case("text/event-stream")
}

fn parse_api_error(status: StatusCode, body: &[u8], scrubber: &Scrubber) -> OpencodeError {
    let payload: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let (tag, message) = extract_api_error(&payload);
    OpencodeError::Api {
        status: status.as_u16(),
        tag: tag.map(|value| scrubber.scrub(&value)),
        message: message.map(|value| scrubber.scrub(&value)),
    }
}

fn extract_api_error(payload: &Value) -> (Option<String>, Option<String>) {
    let Some(object) = payload.as_object() else {
        return (None, None);
    };
    let mut tag = object
        .get("_tag")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .or_else(|| object.get("tag").and_then(Value::as_str).map(str::to_owned));
    let mut message = object
        .get("message")
        .and_then(Value::as_str)
        .map(str::to_owned);
    if let Some(error) = object.get("error") {
        match error {
            Value::String(text) => {
                if message.is_none() {
                    message = Some(text.clone());
                }
            }
            Value::Object(inner) => {
                if tag.is_none() {
                    tag = inner
                        .get("_tag")
                        .or_else(|| inner.get("type"))
                        .or_else(|| inner.get("tag"))
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                }
                if message.is_none() {
                    message = inner
                        .get("message")
                        .and_then(Value::as_str)
                        .map(str::to_owned);
                }
            }
            _ => {}
        }
    }
    (tag, message)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD;
    use ghost_link_core::Redacted;
    use serde_json::Value;

    use super::{OpencodeClient, OpencodeError, Scrubber, StatusCode, parse_api_error};
    use crate::PINNED_OPENCODE_VERSION;

    fn fixture(name: &str) -> Value {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../docs/spikes/2026-12-29-opencode-v2.7.0-api/fixtures")
            .join(name);
        let text = std::fs::read_to_string(path).expect("read fixture");
        serde_json::from_str(&text).expect("parse fixture JSON")
    }

    #[test]
    fn error_shape_fixtures_parse_into_typed_api_errors() {
        let shapes = fixture("error-shapes.json");
        let scrubber = Scrubber::new(
            Redacted::new("not-a-real-password".to_owned()),
            &crate::Url::parse("http://127.0.0.1:4096/").expect("base URL"),
        );
        let cases = [
            (
                "unauthorized_401",
                StatusCode::UNAUTHORIZED,
                "UnauthorizedError",
                "Authentication required",
            ),
            (
                "prompt_id_conflict_409",
                StatusCode::CONFLICT,
                "ConflictError",
                "Prompt message ID conflicts with an existing durable record: msg_test_1",
            ),
            (
                "permission_not_found_404",
                StatusCode::NOT_FOUND,
                "PermissionNotFoundError",
                "Permission request not found: per_test_001",
            ),
            (
                "form_already_settled_409",
                StatusCode::CONFLICT,
                "FormAlreadySettledError",
                "Form already settled: frm_test_001",
            ),
        ];
        for (key, status, expected_tag, expected_message) in cases {
            let body = serde_json::to_vec(&shapes[key]).expect("serialize fixture shape");
            let error = parse_api_error(status, &body, &scrubber);
            match error {
                OpencodeError::Api {
                    status: actual_status,
                    tag,
                    message,
                } => {
                    assert_eq!(actual_status, status.as_u16());
                    assert_eq!(tag.as_deref(), Some(expected_tag));
                    assert_eq!(message.as_deref(), Some(expected_message));
                }
                other => panic!("unexpected error variant: {other:?}"),
            }
        }
    }

    #[test]
    fn wrapped_error_shape_is_supported_and_scrubbed() {
        let password = "not-a-real-password";
        let base_url = crate::Url::parse("http://127.0.0.1:4096/").expect("base URL");
        let scrubber = Scrubber::new(Redacted::new(password.to_owned()), &base_url);
        let auth = format!("Basic {}", STANDARD.encode(format!("opencode:{password}")));
        let body = format!(
            r#"{{"error":{{"type":"BadRequestError","message":"bad {password} opencode:{password} {auth} http://127.0.0.1:4096/"}}}}"#
        );
        let error = parse_api_error(StatusCode::BAD_REQUEST, body.as_bytes(), &scrubber);
        match error {
            OpencodeError::Api {
                status,
                tag,
                message,
            } => {
                assert_eq!(status, 400);
                assert_eq!(tag.as_deref(), Some("BadRequestError"));
                let message = message.expect("message");
                for secret in [password, auth.as_str(), "http://127.0.0.1:4096"] {
                    assert!(!message.contains(secret), "secret leaked: {message}");
                }
                assert!(message.contains("[REDACTED]"));
            }
            other => panic!("unexpected error variant: {other:?}"),
        }
    }

    #[test]
    fn transcription_request_and_response_debug_are_redacted() {
        use super::{
            TRANSCRIPTION_AUDIO_NAME, TranscriptionAudio, TranscriptionData, TranscriptionModelRef,
            TranscriptionRequest,
        };
        let payload = STANDARD.encode(b"OggS-secret-audio-bytes");
        let request = TranscriptionRequest {
            model: TranscriptionModelRef {
                provider_id: "mockmock",
                id: "audio-model",
            },
            audio: TranscriptionAudio {
                data: &payload,
                mime: "audio/ogg",
                name: TRANSCRIPTION_AUDIO_NAME,
            },
        };
        let request_debug = format!("{request:?}");
        for secret in [payload.as_str(), "mockmock", "audio-model", "voice.ogg"] {
            assert!(
                !request_debug.contains(secret),
                "leaked {secret}: {request_debug}"
            );
        }
        assert!(request_debug.contains("[REDACTED]"), "{request_debug}");

        let data = TranscriptionData {
            text: "secret transcript text".to_owned(),
        };
        let response_debug = format!("{data:?}");
        assert!(!response_debug.contains("secret transcript text"));
        assert!(response_debug.contains("[REDACTED]"));
    }

    #[test]
    fn pinned_version_constant_matches_spike_fixture() {
        assert_eq!(PINNED_OPENCODE_VERSION, "2.7.0");
        let info = fixture("server-info.json");
        assert_eq!(info["version"], PINNED_OPENCODE_VERSION);
        let _ = OpencodeClient::new(
            crate::Url::parse("http://127.0.0.1:4096/").expect("base URL"),
            Redacted::new("not-a-real-password".to_owned()),
            Duration::from_secs(1),
        )
        .expect("client builds");
    }
}
