//! Thin outbound Telegram Bot API HTTP client.

use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use ghost_link_core::{
    CALLBACK_DATA_MAX_BYTES, CallbackQueryUpdate, ChatKind, ImageAttachment, ImageMime,
    MAX_IMAGE_ATTACHMENT_BYTES, MAX_IMAGE_REPORTED_FILE_SIZE, MAX_VOICE_DURATION_SECS,
    MAX_VOICE_REPORTED_FILE_SIZE, MessageAttachment, MessageUpdate, PDF_MIME, PdfAttachment,
    Redacted, StoppedGenerationUpdate, VOICE_MIME, VoiceAttachment, is_valid_media_group_id,
    is_valid_telegram_file_id, sanitize_attachment_file_name,
};
use reqwest::multipart::{Form, Part};
use reqwest::redirect::Policy;
use reqwest::{Client, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use url::{Host, Url};

use crate::error::TelegramError;
use crate::types::{BotCommand, DraftOptions, InlineButton, MAX_BOT_COMMANDS, Update};

const DEFAULT_BASE_URL: &str = "https://api.telegram.org/";
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const POLL_TIMEOUT_GRACE_SECS: u64 = 10;
const MAX_PARSE_MODE_BYTES: usize = 32;
const MAX_DOCUMENT_FILENAME_BYTES: usize = 255;
const MAX_DOCUMENT_BYTES: usize = 50 * 1024 * 1024;
const MAX_DOCUMENT_CAPTION_CHARS: usize = 1024;
const MAX_PHOTO_CAPTION_UTF16_UNITS: usize = 1024;
const MAX_REMOTE_FILE_PATH_BYTES: usize = 512;
const FILE_DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(30);
const UNSUPPORTED_MEDIA_KEYS: &[&str] = &[
    "animation",
    "audio",
    "sticker",
    "video",
    "video_note",
    "contact",
    "location",
    "venue",
    "poll",
    "dice",
    "game",
    "invoice",
    "successful_payment",
    "story",
    "paid_media",
];
/// Maximum text length accepted by `sendMessageDraft`, in UTF-16 code units.
pub const MAX_DRAFT_TEXT_UTF16_UNITS: usize = 4096;
/// Upper bound applied to Telegram `parameters.retry_after`, in seconds.
///
/// Telegram normally sends small values. Larger positive integers are clamped
/// to this bound so a malformed or hostile response cannot park an outbox item
/// indefinitely; zero, negative, fractional, string, or missing values are
/// ignored and callers fall back to their own bounded backoff.
pub const MAX_RETRY_AFTER_SECS: u64 = 86_400;

/// Result of `getFile`: a relative Telegram file path and optional size.
///
/// The manual [`fmt::Debug`] implementation redacts the path.
#[derive(Clone, PartialEq, Eq)]
pub struct TelegramFile {
    file_path: String,
    file_size: Option<u64>,
}

impl TelegramFile {
    /// Relative path for the Bot API file download endpoint.
    pub fn file_path(&self) -> &str {
        &self.file_path
    }

    /// Telegram-reported file size, when present.
    pub const fn file_size(&self) -> Option<u64> {
        self.file_size
    }
}

impl fmt::Debug for TelegramFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramFile")
            .field("file_path", &"[REDACTED]")
            .field("file_size", &self.file_size)
            .finish()
    }
}

/// Thin async client for the outbound Telegram Bot API methods used by GhostLink.
///
/// The bot token is stored in a [`Redacted`] wrapper and is never rendered by
/// the client's [`fmt::Debug`] implementation. Request errors are sanitized so
/// neither `Display` nor `Debug` includes the token or full request URL.
///
/// Create a production client with [`TelegramClient::new`], or use
/// [`TelegramClient::with_base_url`] for tests and loopback proxies.
pub struct TelegramClient {
    base_url: Url,
    token: Redacted<String>,
    http: Client,
}

#[derive(Serialize)]
struct BotCommandScopeChat {
    #[serde(rename = "type")]
    scope_type: &'static str,
    chat_id: i64,
}

impl BotCommandScopeChat {
    const fn new(chat_id: i64) -> Self {
        Self {
            scope_type: "chat",
            chat_id,
        }
    }
}

impl fmt::Debug for TelegramClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TelegramClient")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl TelegramClient {
    /// Creates a client for `https://api.telegram.org/`.
    pub fn new(token: Redacted<String>) -> Result<Self, TelegramError> {
        let base_url = Url::parse(DEFAULT_BASE_URL).map_err(|_| TelegramError::InvalidBaseUrl)?;
        Self::with_base_url(token, base_url)
    }

    /// Creates a client for a custom base URL.
    ///
    /// The base URL must use HTTPS, or HTTP only for a loopback host
    /// (`127.0.0.0/8`, `::1`, or `localhost`). It must not contain
    /// credentials, a query, a fragment, or a non-root path. Redirects are
    /// disabled so the request path containing the token cannot be forwarded
    /// to another host.
    pub fn with_base_url(token: Redacted<String>, base_url: Url) -> Result<Self, TelegramError> {
        validate_base_url(&base_url)?;
        let http = Client::builder()
            .redirect(Policy::none())
            .build()
            .map_err(|error| sanitize_transport_error(error, token.expose_secret()))?;
        Ok(Self {
            base_url,
            token,
            http,
        })
    }

    /// Calls `deleteWebhook` and returns Telegram's boolean result.
    pub async fn delete_webhook(&self) -> Result<bool, TelegramError> {
        let body = Map::new();
        self.post_json("deleteWebhook", &body, DEFAULT_REQUEST_TIMEOUT)
            .await
    }

    /// Calls unscoped `setMyCommands` with the given command menu.
    ///
    /// Kept for compatibility; the daemon uses
    /// [`Self::set_my_commands_for_chat`] to scope the menu to allowlisted
    /// owner chats only. Command fields are validated before any network
    /// request, and at most 100 commands may be supplied.
    pub async fn set_my_commands(&self, commands: &[BotCommand]) -> Result<bool, TelegramError> {
        validate_bot_commands(commands)?;

        #[derive(Serialize)]
        struct SetMyCommandsRequest<'a> {
            commands: &'a [BotCommand],
        }

        let body = SetMyCommandsRequest { commands };
        self.post_json("setMyCommands", &body, DEFAULT_REQUEST_TIMEOUT)
            .await
    }

    /// Calls `setMyCommands` scoped to one positive Telegram chat ID.
    ///
    /// Sends `{commands: [...], scope: {type: "chat", chat_id}}` so the menu is
    /// visible only in that allowlisted owner chat. The chat ID and command
    /// fields are validated before any network request; errors are sanitized
    /// like every other client call and never contain the bot token.
    pub async fn set_my_commands_for_chat(
        &self,
        commands: &[BotCommand],
        chat_id: i64,
    ) -> Result<bool, TelegramError> {
        validate_positive_chat_id(chat_id)?;
        validate_bot_commands(commands)?;

        #[derive(Serialize)]
        struct SetMyCommandsForChatRequest<'a> {
            commands: &'a [BotCommand],
            scope: BotCommandScopeChat,
        }

        let body = SetMyCommandsForChatRequest {
            commands,
            scope: BotCommandScopeChat::new(chat_id),
        };
        self.post_json("setMyCommands", &body, DEFAULT_REQUEST_TIMEOUT)
            .await
    }

    /// Calls `deleteMyCommands` scoped to one positive Telegram chat ID.
    ///
    /// Sends `{scope: {type: "chat", chat_id}}`, clearing the command menu for
    /// that chat only. The chat ID is validated before any network request and
    /// errors are sanitized like every other client call.
    pub async fn delete_my_commands_for_chat(&self, chat_id: i64) -> Result<bool, TelegramError> {
        validate_positive_chat_id(chat_id)?;

        #[derive(Serialize)]
        struct DeleteMyCommandsForChatRequest {
            scope: BotCommandScopeChat,
        }

        let body = DeleteMyCommandsForChatRequest {
            scope: BotCommandScopeChat::new(chat_id),
        };
        self.post_json("deleteMyCommands", &body, DEFAULT_REQUEST_TIMEOUT)
            .await
    }

    /// Calls `getUpdates` with long-polling parameters and maps the result.
    ///
    /// `offset` is omitted from the JSON body when `None`. The per-request
    /// HTTP timeout is `timeout_secs + 10` seconds, saturating on overflow.
    /// Message updates are reduced to [`Update::Message`], callback queries to
    /// [`Update::CallbackQuery`], `stopped_message_generation` to
    /// [`Update::StoppedMessageGeneration`], and every other update type
    /// becomes [`Update::Unsupported`] so the caller can advance its offset.
    pub async fn get_updates(
        &self,
        offset: Option<i64>,
        timeout_secs: u64,
        allowed_updates: &[&str],
    ) -> Result<Vec<Update>, TelegramError> {
        #[derive(Serialize)]
        struct GetUpdatesRequest<'a, 'b> {
            #[serde(skip_serializing_if = "Option::is_none")]
            offset: Option<i64>,
            timeout: u64,
            allowed_updates: &'a [&'b str],
        }

        let body = GetUpdatesRequest {
            offset,
            timeout: timeout_secs,
            allowed_updates,
        };
        let http_timeout = Duration::from_secs(
            timeout_secs
                .saturating_add(POLL_TIMEOUT_GRACE_SECS)
                .max(POLL_TIMEOUT_GRACE_SECS),
        );
        let result: Value = self.post_json("getUpdates", &body, http_timeout).await?;
        parse_updates(&result)
    }

    /// Calls `getFile` for a Telegram `file_id` and returns a validated path.
    ///
    /// `file_id` must be bounded printable ASCII without whitespace. The
    /// returned `file_path` must be a safe relative path (bounded, no leading
    /// slash, no `..`, no control characters or unusual bytes). The optional
    /// `file_size` must be a positive integer when present. API errors are
    /// scrubbed of both the bot token and the `file_id`.
    pub async fn get_file(&self, file_id: &str) -> Result<TelegramFile, TelegramError> {
        if !is_valid_telegram_file_id(file_id) {
            return Err(TelegramError::InvalidRequest(
                "file_id must be bounded printable ASCII without whitespace".to_owned(),
            ));
        }

        #[derive(Serialize)]
        struct GetFileRequest<'a> {
            file_id: &'a str,
        }

        #[derive(Deserialize)]
        struct GetFileResult {
            file_path: String,
            #[serde(default)]
            file_size: Option<i64>,
        }

        let body = GetFileRequest { file_id };
        let result: GetFileResult = self
            .post_json("getFile", &body, DEFAULT_REQUEST_TIMEOUT)
            .await
            .map_err(|error| scrub_telegram_error_secret(error, file_id))?;
        if validate_remote_file_path(&result.file_path).is_err() {
            return Err(TelegramError::InvalidResponse(
                "getFile returned an unsafe file_path".to_owned(),
            ));
        }
        let file_size = match result.file_size {
            None => None,
            Some(size) if size > 0 => Some(u64::try_from(size).map_err(|_| {
                TelegramError::InvalidResponse("getFile returned an invalid file_size".to_owned())
            })?),
            Some(_) => {
                return Err(TelegramError::InvalidResponse(
                    "getFile returned an invalid file_size".to_owned(),
                ));
            }
        };
        Ok(TelegramFile {
            file_path: result.file_path,
            file_size,
        })
    }

    /// Downloads a Telegram file from the Bot API file endpoint with a hard cap.
    ///
    /// `file_path` is the safe relative path returned by [`Self::get_file`].
    /// The request uses `GET <api_base>/file/bot<token>/<file_path>`, disables
    /// redirects, applies a bounded timeout, rejects oversized
    /// `Content-Length` values and streams chunks while enforcing
    /// [`MAX_IMAGE_ATTACHMENT_BYTES`]. Empty bodies are rejected. Errors never
    /// include the token or request URL.
    pub async fn download_file_bytes(&self, file_path: &str) -> Result<Vec<u8>, TelegramError> {
        self.download_file_bytes_capped(file_path, MAX_IMAGE_ATTACHMENT_BYTES)
            .await
    }

    /// Downloads a Telegram file with an explicit decoded-byte cap.
    ///
    /// Used by album dispatch to apply the per-image and remaining album-total
    /// budgets. The cap must be positive; path validation, disabled redirects,
    /// bounded timeout, zero-byte rejection, and token scrubbing are identical
    /// to [`Self::download_file_bytes`].
    pub async fn download_file_bytes_capped(
        &self,
        file_path: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>, TelegramError> {
        if max_bytes == 0 {
            return Err(TelegramError::InvalidRequest(
                "download byte cap must be positive".to_owned(),
            ));
        }
        if validate_remote_file_path(file_path).is_err() {
            return Err(TelegramError::InvalidRequest(
                "file_path must be a safe relative path".to_owned(),
            ));
        }
        let url = self.file_download_url(file_path)?;
        let mut response = self
            .http
            .get(url)
            .timeout(FILE_DOWNLOAD_TIMEOUT)
            .send()
            .await
            .map_err(|error| self.map_transport_error(error))?;
        let status = response.status();
        if !status.is_success() {
            return Err(TelegramError::Request(format!(
                "Telegram file download failed with HTTP {}",
                status.as_u16()
            )));
        }
        if let Some(length) = response.content_length()
            && length > max_bytes
        {
            return Err(TelegramError::FileTooLarge);
        }
        let mut body = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| self.map_transport_error(error))?
        {
            if u64::try_from(body.len() + chunk.len()).unwrap_or(u64::MAX) > max_bytes {
                return Err(TelegramError::FileTooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        if body.is_empty() {
            return Err(TelegramError::InvalidResponse(
                "Telegram file download returned an empty body".to_owned(),
            ));
        }
        Ok(body)
    }

    /// Sends a plain text message to `chat_id`.
    ///
    /// Extra fields in Telegram's returned `Message` object are ignored; the
    /// numeric `message_id` must be present and positive.
    pub async fn send_message(&self, chat_id: i64, text: &str) -> Result<(), TelegramError> {
        #[derive(Serialize)]
        struct SendMessageRequest<'a> {
            chat_id: i64,
            text: &'a str,
        }

        let body = SendMessageRequest { chat_id, text };
        let result: MessageResult = self
            .post_json("sendMessage", &body, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        validate_sent_message(result, "sendMessage")
    }

    /// Sends a text message formatted with the given Telegram `parse_mode`.
    ///
    /// `parse_mode` must be non-empty, short, and free of control characters.
    /// Invalid values are rejected with [`TelegramError::InvalidRequest`]
    /// before any network request is made.
    pub async fn send_formatted_message(
        &self,
        chat_id: i64,
        text: &str,
        parse_mode: &str,
    ) -> Result<(), TelegramError> {
        validate_parse_mode(parse_mode)?;

        #[derive(Serialize)]
        struct SendFormattedMessageRequest<'a> {
            chat_id: i64,
            text: &'a str,
            parse_mode: &'a str,
        }

        let body = SendFormattedMessageRequest {
            chat_id,
            text,
            parse_mode,
        };
        let result: MessageResult = self
            .post_json("sendMessage", &body, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        validate_sent_message(result, "sendMessage")
    }

    /// Uploads one photo to `chat_id` with `sendPhoto` multipart/form-data.
    ///
    /// Only JPEG, PNG, and WebP are accepted via [`ImageMime`]. The payload
    /// must be non-empty and at most [`MAX_IMAGE_ATTACHMENT_BYTES`] (10 MiB).
    /// `chat_id` must be positive. The optional caption is limited to 1024
    /// UTF-16 code units; `parse_mode`, when present, is validated like
    /// [`Self::send_formatted_message`]. The multipart filename is a fixed safe
    /// name (`image.jpg`, `image.png`, or `image.webp`) with the matching MIME
    /// type. Validation happens before any network request; errors are
    /// sanitized without the token, payload bytes/base64, caption, or filename.
    /// This performs one HTTP attempt and never retries.
    pub async fn send_photo(
        &self,
        chat_id: i64,
        bytes: &[u8],
        mime: ImageMime,
        caption: Option<&str>,
        parse_mode: Option<&str>,
    ) -> Result<(), TelegramError> {
        validate_positive_chat_id(chat_id)?;
        if bytes.is_empty() {
            return Err(TelegramError::InvalidRequest(
                "photo must not be empty".to_owned(),
            ));
        }
        if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_IMAGE_ATTACHMENT_BYTES {
            return Err(TelegramError::InvalidRequest(format!(
                "photo must be at most {MAX_IMAGE_ATTACHMENT_BYTES} bytes"
            )));
        }
        if let Some(caption) = caption
            && utf16_len(caption) > MAX_PHOTO_CAPTION_UTF16_UNITS
        {
            return Err(TelegramError::InvalidRequest(format!(
                "photo caption must be at most {MAX_PHOTO_CAPTION_UTF16_UNITS} UTF-16 code units"
            )));
        }
        if let Some(parse_mode) = parse_mode {
            validate_parse_mode(parse_mode)?;
        }

        let filename = format!("image.{}", mime.extension());
        let part = Part::bytes(bytes.to_vec())
            .file_name(filename.clone())
            .mime_str(mime.as_str())
            .map_err(|_| TelegramError::InvalidRequest("photo MIME type is invalid".to_owned()))?;
        let mut form = Form::new()
            .text("chat_id", chat_id.to_string())
            .part("photo", part);
        if let Some(caption) = caption {
            form = form.text("caption", caption.to_owned());
        }
        if let Some(parse_mode) = parse_mode {
            form = form.text("parse_mode", parse_mode.to_owned());
        }

        let result: Result<MessageResult, TelegramError> = self
            .post_multipart("sendPhoto", form, DEFAULT_REQUEST_TIMEOUT)
            .await;
        let result =
            result.map_err(|error| scrub_photo_error(error, bytes, mime, caption, &filename))?;
        validate_sent_message(result, "sendPhoto")
    }

    /// Sends an ephemeral draft preview with `sendMessageDraft` to a private chat.
    ///
    /// `chat_id` and `draft_id` must be positive; the same non-zero `draft_id`
    /// animates/replaces the same ephemeral draft bubble. `text` may be empty
    /// and is limited to 4096 UTF-16 code units. The Bot API returns the
    /// boolean `true` on success; any other result is rejected. Drafts are
    /// ephemeral and never replace the final message, which callers must still
    /// send with [`Self::send_message`] or [`Self::send_formatted_message`].
    ///
    /// This convenience method omits the optional native Stop flags, preserving
    /// the original request shape. Use [`Self::send_message_draft_with_options`]
    /// with [`DraftOptions::stoppable`] to enable `can_stop`/`keep_on_stop`.
    pub async fn send_message_draft(
        &self,
        chat_id: i64,
        draft_id: i64,
        text: &str,
    ) -> Result<(), TelegramError> {
        self.send_message_draft_with_options(chat_id, draft_id, text, DraftOptions::default())
            .await
    }

    /// Sends an ephemeral draft preview with optional native Stop flags.
    ///
    /// Validation is identical to [`Self::send_message_draft`]: positive
    /// `chat_id` and `draft_id`, and `text` limited to 4096 UTF-16 code units.
    /// `can_stop` and `keep_on_stop` are omitted from the JSON body when
    /// `false`; `keep_on_stop` only has an effect when `can_stop` is `true`.
    /// The strict `true` result requirement, single-attempt behavior, and
    /// token-safe sanitized errors are unchanged.
    pub async fn send_message_draft_with_options(
        &self,
        chat_id: i64,
        draft_id: i64,
        text: &str,
        options: DraftOptions,
    ) -> Result<(), TelegramError> {
        if chat_id <= 0 {
            return Err(TelegramError::InvalidRequest(
                "chat_id must be positive".to_owned(),
            ));
        }
        if draft_id <= 0 {
            return Err(TelegramError::InvalidRequest(
                "draft_id must be positive".to_owned(),
            ));
        }
        if utf16_len(text) > MAX_DRAFT_TEXT_UTF16_UNITS {
            return Err(TelegramError::InvalidRequest(format!(
                "draft text must be at most {MAX_DRAFT_TEXT_UTF16_UNITS} UTF-16 code units"
            )));
        }

        #[derive(Serialize)]
        struct SendMessageDraftRequest<'a> {
            chat_id: i64,
            draft_id: i64,
            text: &'a str,
            #[serde(skip_serializing_if = "is_false")]
            can_stop: bool,
            #[serde(skip_serializing_if = "is_false")]
            keep_on_stop: bool,
        }

        let body = SendMessageDraftRequest {
            chat_id,
            draft_id,
            text,
            can_stop: options.can_stop,
            keep_on_stop: options.keep_on_stop,
        };
        let result: bool = self
            .post_json("sendMessageDraft", &body, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        if !result {
            return Err(TelegramError::InvalidResponse(
                "sendMessageDraft returned false".to_owned(),
            ));
        }
        Ok(())
    }

    /// Uploads a document to `chat_id` with `sendDocument` multipart/form-data.
    ///
    /// `filename` must be a simple non-empty filename without path separators
    /// or control characters. The caption is limited to 1024 characters and
    /// the payload to 50 MiB. Invalid requests are rejected before any network
    /// request is made. The MIME type is inferred from `.md`/`.txt` extensions
    /// and defaults to `application/octet-stream`.
    pub async fn send_document(
        &self,
        chat_id: i64,
        filename: &str,
        bytes: &[u8],
        caption: Option<&str>,
        parse_mode: Option<&str>,
    ) -> Result<(), TelegramError> {
        validate_filename(filename)?;
        if bytes.is_empty() {
            return Err(TelegramError::InvalidRequest(
                "document must not be empty".to_owned(),
            ));
        }
        if bytes.len() > MAX_DOCUMENT_BYTES {
            return Err(TelegramError::InvalidRequest(format!(
                "document must be at most {MAX_DOCUMENT_BYTES} bytes"
            )));
        }
        if let Some(caption) = caption
            && caption.chars().count() > MAX_DOCUMENT_CAPTION_CHARS
        {
            return Err(TelegramError::InvalidRequest(format!(
                "document caption must be at most {MAX_DOCUMENT_CAPTION_CHARS} characters"
            )));
        }
        if let Some(parse_mode) = parse_mode {
            validate_parse_mode(parse_mode)?;
        }

        let mime = document_mime_type(filename);
        let part = Part::bytes(bytes.to_vec())
            .file_name(filename.to_owned())
            .mime_str(mime)
            .map_err(|_| {
                TelegramError::InvalidRequest("document MIME type is invalid".to_owned())
            })?;
        let mut form = Form::new()
            .text("chat_id", chat_id.to_string())
            .part("document", part);
        if let Some(caption) = caption {
            form = form.text("caption", caption.to_owned());
        }
        if let Some(parse_mode) = parse_mode {
            form = form.text("parse_mode", parse_mode.to_owned());
        }

        let result: MessageResult = self
            .post_multipart("sendDocument", form, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        validate_sent_message(result, "sendDocument")
    }

    /// Sends a text message with an inline keyboard and returns its message ID.
    ///
    /// Each row in `buttons` becomes one row of the inline keyboard. Callback
    /// data must be 1–64 bytes; invalid keyboards are rejected with
    /// [`TelegramError::InvalidRequest`] before any network request is made.
    pub async fn send_message_with_keyboard(
        &self,
        chat_id: i64,
        text: &str,
        buttons: &[Vec<InlineButton>],
    ) -> Result<i64, TelegramError> {
        self.send_keyboard_message(chat_id, text, None, buttons)
            .await
    }

    /// Sends a formatted text message with an inline keyboard and returns its
    /// message ID.
    ///
    /// `parse_mode` is validated like [`Self::send_formatted_message`]. The
    /// keyboard is validated like [`Self::send_message_with_keyboard`].
    pub async fn send_formatted_message_with_keyboard(
        &self,
        chat_id: i64,
        text: &str,
        parse_mode: &str,
        buttons: &[Vec<InlineButton>],
    ) -> Result<i64, TelegramError> {
        validate_parse_mode(parse_mode)?;
        self.send_keyboard_message(chat_id, text, Some(parse_mode), buttons)
            .await
    }

    async fn send_keyboard_message(
        &self,
        chat_id: i64,
        text: &str,
        parse_mode: Option<&str>,
        buttons: &[Vec<InlineButton>],
    ) -> Result<i64, TelegramError> {
        validate_inline_keyboard(buttons)?;

        #[derive(Serialize)]
        struct InlineKeyboardMarkup<'a> {
            inline_keyboard: &'a [Vec<InlineButton>],
        }

        #[derive(Serialize)]
        struct SendMessageWithKeyboardRequest<'a> {
            chat_id: i64,
            text: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            parse_mode: Option<&'a str>,
            reply_markup: InlineKeyboardMarkup<'a>,
        }

        let body = SendMessageWithKeyboardRequest {
            chat_id,
            text,
            parse_mode,
            reply_markup: InlineKeyboardMarkup {
                inline_keyboard: buttons,
            },
        };
        let result: MessageResult = self
            .post_json("sendMessage", &body, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        validate_sent_message_id(result, "sendMessage")
    }

    /// Removes the inline keyboard from a message with `editMessageReplyMarkup`.
    ///
    /// `chat_id` and `message_id` must be positive. The request sends an empty
    /// `inline_keyboard`, making stale buttons unclickable. Telegram may return
    /// either `true` or the edited `Message`; both are accepted.
    pub async fn edit_message_reply_markup(
        &self,
        chat_id: i64,
        message_id: i64,
    ) -> Result<(), TelegramError> {
        if chat_id <= 0 {
            return Err(TelegramError::InvalidRequest(
                "chat_id must be positive".to_owned(),
            ));
        }
        if message_id <= 0 {
            return Err(TelegramError::InvalidRequest(
                "message_id must be positive".to_owned(),
            ));
        }

        #[derive(Serialize)]
        struct InlineKeyboardMarkup<'a> {
            inline_keyboard: &'a [Vec<InlineButton>],
        }

        #[derive(Serialize)]
        struct EditMessageReplyMarkupRequest<'a> {
            chat_id: i64,
            message_id: i64,
            reply_markup: InlineKeyboardMarkup<'a>,
        }

        let empty: &[Vec<InlineButton>] = &[];
        let body = EditMessageReplyMarkupRequest {
            chat_id,
            message_id,
            reply_markup: InlineKeyboardMarkup {
                inline_keyboard: empty,
            },
        };
        let result: Value = self
            .post_json("editMessageReplyMarkup", &body, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        match result {
            Value::Bool(true) => Ok(()),
            Value::Object(object) => {
                let edited_id = object.get("message_id").and_then(Value::as_i64);
                if edited_id.is_some_and(|id| id > 0) {
                    Ok(())
                } else {
                    Err(TelegramError::InvalidResponse(
                        "editMessageReplyMarkup returned a message without a positive message_id"
                            .to_owned(),
                    ))
                }
            }
            _ => Err(TelegramError::InvalidResponse(
                "editMessageReplyMarkup returned an unexpected result".to_owned(),
            )),
        }
    }

    /// Answers a callback query, optionally showing a short notification text.
    ///
    /// Telegram's boolean `true` result is required; a `false` result is
    /// treated as an invalid response.
    pub async fn answer_callback_query(
        &self,
        callback_query_id: &str,
        text: Option<&str>,
    ) -> Result<(), TelegramError> {
        if callback_query_id.trim().is_empty() {
            return Err(TelegramError::InvalidRequest(
                "callback_query_id must not be empty".to_owned(),
            ));
        }

        #[derive(Serialize)]
        struct AnswerCallbackQueryRequest<'a> {
            callback_query_id: &'a str,
            #[serde(skip_serializing_if = "Option::is_none")]
            text: Option<&'a str>,
        }

        let body = AnswerCallbackQueryRequest {
            callback_query_id,
            text,
        };
        let result: bool = self
            .post_json("answerCallbackQuery", &body, DEFAULT_REQUEST_TIMEOUT)
            .await?;
        if !result {
            return Err(TelegramError::InvalidResponse(
                "answerCallbackQuery returned false".to_owned(),
            ));
        }
        Ok(())
    }

    fn method_url(&self, method: &str) -> Result<Url, TelegramError> {
        let mut url = self.base_url.clone();
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| TelegramError::InvalidBaseUrl)?;
            segments.clear();
            segments.push(&format!("bot{}", self.token.expose_secret()));
            segments.push(method);
        }
        Ok(url)
    }

    fn file_download_url(&self, file_path: &str) -> Result<Url, TelegramError> {
        let mut url = self.base_url.clone();
        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|_| TelegramError::InvalidBaseUrl)?;
            segments.clear();
            segments.push("file");
            segments.push(&format!("bot{}", self.token.expose_secret()));
            for segment in file_path.split('/') {
                segments.push(segment);
            }
        }
        Ok(url)
    }

    fn map_transport_error(&self, error: reqwest::Error) -> TelegramError {
        sanitize_transport_error(error, self.token.expose_secret())
    }

    async fn post_json<T: DeserializeOwned>(
        &self,
        method: &str,
        body: &impl Serialize,
        timeout: Duration,
    ) -> Result<T, TelegramError> {
        let url = self.method_url(method)?;
        let response = self
            .http
            .post(url)
            .timeout(timeout)
            .json(body)
            .send()
            .await
            .map_err(|error| self.map_transport_error(error))?;
        self.read_api_response(method, response).await
    }

    async fn post_multipart<T: DeserializeOwned>(
        &self,
        method: &str,
        form: Form,
        timeout: Duration,
    ) -> Result<T, TelegramError> {
        let url = self.method_url(method)?;
        let response = self
            .http
            .post(url)
            .timeout(timeout)
            .multipart(form)
            .send()
            .await
            .map_err(|error| self.map_transport_error(error))?;
        self.read_api_response(method, response).await
    }

    async fn read_api_response<T: DeserializeOwned>(
        &self,
        method: &str,
        response: reqwest::Response,
    ) -> Result<T, TelegramError> {
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|error| self.map_transport_error(error))?;

        let payload: Value = serde_json::from_slice(&bytes).map_err(|_| {
            TelegramError::InvalidResponse(format!(
                "Telegram API returned a non-JSON response (HTTP {})",
                status.as_u16()
            ))
        })?;
        let object = payload.as_object().ok_or_else(|| {
            TelegramError::InvalidResponse(format!(
                "Telegram API returned a non-object JSON response (HTTP {})",
                status.as_u16()
            ))
        })?;

        let ok = object.get("ok").and_then(Value::as_bool);
        if ok == Some(false) || !status.is_success() {
            if ok == Some(false)
                || object.contains_key("error_code")
                || object.contains_key("description")
            {
                return Err(parse_api_error(object, status, self.token.expose_secret()));
            }
            return Err(TelegramError::InvalidResponse(format!(
                "Telegram API returned HTTP {} without an error object",
                status.as_u16()
            )));
        }
        if ok != Some(true) {
            return Err(TelegramError::InvalidResponse(
                "Telegram API response is missing the ok flag".to_owned(),
            ));
        }

        let result = object.get("result").ok_or_else(|| {
            TelegramError::InvalidResponse(
                "Telegram API response is missing the result field".to_owned(),
            )
        })?;
        serde_json::from_value::<T>(result.clone()).map_err(|_| {
            TelegramError::InvalidResponse(format!("unexpected Telegram API result for {method}"))
        })
    }
}

#[derive(Deserialize)]
struct MessageResult {
    message_id: i64,
}

fn validate_sent_message(result: MessageResult, method: &str) -> Result<(), TelegramError> {
    validate_sent_message_id(result, method).map(|_| ())
}

fn validate_sent_message_id(result: MessageResult, method: &str) -> Result<i64, TelegramError> {
    if result.message_id <= 0 {
        return Err(TelegramError::InvalidResponse(format!(
            "{method} returned a non-positive message_id"
        )));
    }
    Ok(result.message_id)
}

fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

fn is_false(value: &bool) -> bool {
    !*value
}

fn scrub_photo_error(
    error: TelegramError,
    bytes: &[u8],
    mime: ImageMime,
    caption: Option<&str>,
    filename: &str,
) -> TelegramError {
    let encoded = STANDARD.encode(bytes);
    let data_url = format!("data:{};base64,{encoded}", mime.as_str());
    let prefix = format!("data:{};base64,", mime.as_str());
    let raw_lossy = String::from_utf8_lossy(bytes);
    let mut secrets: Vec<&str> = vec![
        filename,
        encoded.as_str(),
        data_url.as_str(),
        prefix.as_str(),
    ];
    if let Some(caption) = caption
        && !caption.is_empty()
    {
        secrets.push(caption);
    }
    if !raw_lossy.is_empty() && raw_lossy.len() <= 4096 {
        secrets.push(raw_lossy.as_ref());
    }
    let scrub = |mut value: String| {
        for secret in &secrets {
            if !secret.is_empty() {
                value = value.replace(secret, "[REDACTED]");
            }
        }
        value
    };
    match error {
        TelegramError::Request(message) => TelegramError::Request(scrub(message)),
        TelegramError::Api {
            error_code,
            description,
            retry_after,
        } => TelegramError::Api {
            error_code,
            description: scrub(description),
            retry_after,
        },
        TelegramError::InvalidResponse(message) => TelegramError::InvalidResponse(scrub(message)),
        TelegramError::InvalidRequest(message) => TelegramError::InvalidRequest(scrub(message)),
        other => other,
    }
}

fn validate_positive_chat_id(chat_id: i64) -> Result<(), TelegramError> {
    if chat_id <= 0 {
        return Err(TelegramError::InvalidRequest(
            "chat_id must be positive".to_owned(),
        ));
    }
    Ok(())
}

fn validate_bot_commands(commands: &[BotCommand]) -> Result<(), TelegramError> {
    if commands.len() > MAX_BOT_COMMANDS {
        return Err(TelegramError::InvalidRequest(format!(
            "at most {MAX_BOT_COMMANDS} bot commands may be supplied"
        )));
    }
    for command in commands {
        command.validate()?;
    }
    Ok(())
}

fn validate_parse_mode(parse_mode: &str) -> Result<(), TelegramError> {
    if parse_mode.trim().is_empty() {
        return Err(TelegramError::InvalidRequest(
            "parse_mode must not be empty".to_owned(),
        ));
    }
    if parse_mode.len() > MAX_PARSE_MODE_BYTES {
        return Err(TelegramError::InvalidRequest(format!(
            "parse_mode must be at most {MAX_PARSE_MODE_BYTES} bytes"
        )));
    }
    if parse_mode.chars().any(char::is_control) {
        return Err(TelegramError::InvalidRequest(
            "parse_mode must not contain control characters".to_owned(),
        ));
    }
    Ok(())
}

fn validate_filename(filename: &str) -> Result<(), TelegramError> {
    if filename.trim().is_empty() {
        return Err(TelegramError::InvalidRequest(
            "document filename must not be empty".to_owned(),
        ));
    }
    if filename.len() > MAX_DOCUMENT_FILENAME_BYTES {
        return Err(TelegramError::InvalidRequest(format!(
            "document filename must be at most {MAX_DOCUMENT_FILENAME_BYTES} bytes"
        )));
    }
    if filename.trim() != filename
        || filename == "."
        || filename == ".."
        || filename.contains('/')
        || filename.contains('\\')
        || filename.chars().any(char::is_control)
    {
        return Err(TelegramError::InvalidRequest(
            "document filename must be a simple filename without path separators or control characters"
                .to_owned(),
        ));
    }
    Ok(())
}

fn document_mime_type(filename: &str) -> &'static str {
    let extension = filename.rsplit_once('.').map(|(_, extension)| extension);
    match extension {
        Some(extension) if extension.eq_ignore_ascii_case("md") => "text/markdown",
        Some(extension) if extension.eq_ignore_ascii_case("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

fn validate_inline_keyboard(buttons: &[Vec<InlineButton>]) -> Result<(), TelegramError> {
    for row in buttons {
        if row.is_empty() {
            return Err(TelegramError::InvalidRequest(
                "inline keyboard rows must not be empty".to_owned(),
            ));
        }
        for button in row {
            if button.text.trim().is_empty() {
                return Err(TelegramError::InvalidRequest(
                    "inline button text must not be empty".to_owned(),
                ));
            }
            if button.callback_data.is_empty()
                || button.callback_data.len() > CALLBACK_DATA_MAX_BYTES
            {
                return Err(TelegramError::InvalidRequest(format!(
                    "inline button callback_data must be 1-{CALLBACK_DATA_MAX_BYTES} bytes"
                )));
            }
        }
    }
    Ok(())
}

fn validate_base_url(url: &Url) -> Result<(), TelegramError> {
    let scheme_and_host_ok = match url.scheme() {
        "https" => url.host().is_some(),
        "http" => url.host().is_some_and(host_is_loopback),
        _ => false,
    };
    let no_credentials = url.username().is_empty() && url.password().is_none();
    let root_path = url.path() == "/";
    let no_query_or_fragment = url.query().is_none() && url.fragment().is_none();

    if scheme_and_host_ok && no_credentials && root_path && no_query_or_fragment {
        Ok(())
    } else {
        Err(TelegramError::InvalidBaseUrl)
    }
}

fn host_is_loopback(host: Host<&str>) -> bool {
    match host {
        Host::Domain(name) => name.eq_ignore_ascii_case("localhost"),
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
    }
}

fn sanitize_transport_error(error: reqwest::Error, token: &str) -> TelegramError {
    let message = scrub_secret(error.without_url().to_string(), token);
    TelegramError::Request(message)
}

fn scrub_secret(message: String, token: &str) -> String {
    if token.is_empty() || !message.contains(token) {
        message
    } else {
        message.replace(token, "[REDACTED]")
    }
}

fn parse_api_error(object: &Map<String, Value>, status: StatusCode, token: &str) -> TelegramError {
    let error_code = object
        .get("error_code")
        .and_then(Value::as_i64)
        .unwrap_or_else(|| i64::from(status.as_u16()));
    let description = object
        .get("description")
        .and_then(Value::as_str)
        .map_or_else(
            || format!("Telegram API returned HTTP {}", status.as_u16()),
            |description| scrub_secret(description.to_owned(), token),
        );
    let retry_after = parse_retry_after(object, error_code, status);

    TelegramError::Api {
        error_code,
        description,
        retry_after,
    }
}

/// Extracts `parameters.retry_after` only for rate-limit errors.
///
/// Only a positive JSON integer (1..=MAX) is accepted. Positive values above
/// [`MAX_RETRY_AFTER_SECS`] are normalized to the cap; everything else yields
/// `None` so the caller can use bounded backoff instead.
fn parse_retry_after(
    object: &Map<String, Value>,
    error_code: i64,
    status: StatusCode,
) -> Option<u64> {
    if error_code != 429 && status != StatusCode::TOO_MANY_REQUESTS {
        return None;
    }
    let value = object
        .get("parameters")
        .and_then(Value::as_object)
        .and_then(|parameters| parameters.get("retry_after"))
        .and_then(Value::as_i64)?;
    let positive = u64::try_from(value).ok().filter(|seconds| *seconds > 0)?;
    Some(positive.min(MAX_RETRY_AFTER_SECS))
}

fn parse_updates(result: &Value) -> Result<Vec<Update>, TelegramError> {
    let items = result.as_array().ok_or_else(|| {
        TelegramError::InvalidResponse("getUpdates result is not an array".to_owned())
    })?;
    let mut updates = Vec::with_capacity(items.len());
    for item in items {
        updates.push(parse_update(item)?);
    }
    Ok(updates)
}

fn parse_update(value: &Value) -> Result<Update, TelegramError> {
    let object = value
        .as_object()
        .ok_or_else(|| invalid_update("update is not an object"))?;
    let update_id = object
        .get("update_id")
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid_update("update_id is missing or not an integer"))?;

    let Some(message_value) = object.get("message") else {
        if let Some(callback_value) = object.get("callback_query") {
            return parse_callback_query(update_id, callback_value);
        }
        if let Some(stopped_value) = object.get("stopped_message_generation") {
            return Ok(parse_stopped_message_generation(update_id, stopped_value));
        }
        return Ok(Update::Unsupported { update_id });
    };
    let message = message_value
        .as_object()
        .ok_or_else(|| invalid_update("message is not an object"))?;
    let chat = message
        .get("chat")
        .and_then(Value::as_object)
        .ok_or_else(|| invalid_update("message chat is missing or not an object"))?;
    let chat_id = chat
        .get("id")
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid_update("message chat id is missing or not an integer"))?;
    let chat_kind = map_chat_kind(chat.get("type").and_then(Value::as_str));
    let from_id = message
        .get("from")
        .and_then(Value::as_object)
        .and_then(|from| from.get("id"))
        .and_then(Value::as_i64)
        .and_then(|id| u64::try_from(id).ok())
        .filter(|id| *id > 0);
    let text = message
        .get("text")
        .and_then(Value::as_str)
        .or_else(|| message.get("caption").and_then(Value::as_str))
        .map(str::to_owned);
    let message_date = message
        .get("date")
        .and_then(Value::as_i64)
        .ok_or_else(|| invalid_update("message date is missing or not an integer"))?;
    let message_id = message
        .get("message_id")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0);
    let media_group_id = match message.get("media_group_id") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(group_id)) if is_valid_media_group_id(group_id) => {
            Ok(Some(group_id.clone()))
        }
        Some(_) => Err(()),
    };
    let (media_group_id, attachment) = match media_group_id {
        Ok(group_id) => (group_id, parse_message_attachment(message)),
        Err(()) => (None, Some(MessageAttachment::Unsupported)),
    };

    Ok(Update::Message(MessageUpdate {
        update_id,
        message_id,
        media_group_id,
        from_id,
        chat_id,
        chat_kind,
        text,
        message_date,
        attachment,
    }))
}

/// Parses image/PDF/voice attachment metadata or a typed unsupported-media marker.
///
/// Only one attachment kind per message is accepted: a `photo` array, an
/// image `document` (JPEG/PNG/WebP), a single non-album `application/pdf`
/// `document`, or a single non-album Telegram `voice` message. Presence of any
/// combination, any other media key (`audio` music files remain unsupported),
/// a PDF or voice inside a Telegram media group (`media_group_id`), or
/// malformed/unsupported metadata yields [`MessageAttachment::Unsupported`]
/// without ever downloading or retaining raw payloads.
fn parse_message_attachment(message: &Map<String, Value>) -> Option<MessageAttachment> {
    let photo = message.get("photo").filter(|value| !value.is_null());
    let document = message.get("document").filter(|value| !value.is_null());
    let voice = message.get("voice").filter(|value| !value.is_null());
    let has_media_group_id = message
        .get("media_group_id")
        .is_some_and(|value| !value.is_null());
    let other_media = UNSUPPORTED_MEDIA_KEYS
        .iter()
        .any(|key| message.get(*key).is_some_and(|value| !value.is_null()));
    if other_media {
        return Some(MessageAttachment::Unsupported);
    }
    match (photo, document, voice) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
            Some(MessageAttachment::Unsupported)
        }
        (Some(photo), None, None) => Some(parse_photo_attachment(photo)),
        (None, Some(document), None) => {
            let attachment = parse_document_attachment(document);
            if has_media_group_id && matches!(attachment, MessageAttachment::Pdf(_)) {
                Some(MessageAttachment::Unsupported)
            } else {
                Some(attachment)
            }
        }
        (None, None, Some(voice)) => Some(parse_voice_attachment(voice, has_media_group_id)),
        (None, None, None) => None,
    }
}

fn parse_optional_telegram_file_size(object: &Map<String, Value>) -> Result<Option<u64>, ()> {
    match object.get("file_size") {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let size = value.as_i64().ok_or(())?;
            let size = u64::try_from(size).map_err(|_| ())?;
            if size == 0 || size > MAX_IMAGE_REPORTED_FILE_SIZE {
                return Err(());
            }
            Ok(Some(size))
        }
    }
}

fn parse_photo_attachment(value: &Value) -> MessageAttachment {
    let Some(entries) = value.as_array() else {
        return MessageAttachment::Unsupported;
    };
    if entries.is_empty() {
        return MessageAttachment::Unsupported;
    }
    // Compare by (area, file_size, width, height); keep the first entry on a
    // full tie so selection is deterministic.
    let mut best: Option<((u128, u64, u64, u64), ImageAttachment)> = None;
    for entry in entries {
        let Some(object) = entry.as_object() else {
            return MessageAttachment::Unsupported;
        };
        let Some(file_id) = object
            .get("file_id")
            .and_then(Value::as_str)
            .filter(|id| is_valid_telegram_file_id(id))
        else {
            return MessageAttachment::Unsupported;
        };
        let Some(width) = object
            .get("width")
            .and_then(Value::as_i64)
            .and_then(|width| u64::try_from(width).ok())
            .filter(|width| *width > 0)
        else {
            return MessageAttachment::Unsupported;
        };
        let Some(height) = object
            .get("height")
            .and_then(Value::as_i64)
            .and_then(|height| u64::try_from(height).ok())
            .filter(|height| *height > 0)
        else {
            return MessageAttachment::Unsupported;
        };
        let Ok(file_size) = parse_optional_telegram_file_size(object) else {
            return MessageAttachment::Unsupported;
        };
        let key = (
            u128::from(width) * u128::from(height),
            file_size.unwrap_or(0),
            width,
            height,
        );
        let candidate = ImageAttachment {
            file_id: file_id.to_owned(),
            mime: ImageMime::Jpeg,
            file_size,
            file_name: None,
        };
        if best.as_ref().is_none_or(|(best_key, _)| key > *best_key) {
            best = Some((key, candidate));
        }
    }
    match best {
        Some((_, attachment)) if attachment.is_valid() => MessageAttachment::Image(attachment),
        _ => MessageAttachment::Unsupported,
    }
}

fn parse_document_attachment(value: &Value) -> MessageAttachment {
    let Some(object) = value.as_object() else {
        return MessageAttachment::Unsupported;
    };
    let Some(file_id) = object
        .get("file_id")
        .and_then(Value::as_str)
        .filter(|id| is_valid_telegram_file_id(id))
    else {
        return MessageAttachment::Unsupported;
    };
    let Some(mime_type) = object.get("mime_type").and_then(Value::as_str) else {
        return MessageAttachment::Unsupported;
    };
    let Ok(file_size) = parse_optional_telegram_file_size(object) else {
        return MessageAttachment::Unsupported;
    };
    let file_name = object
        .get("file_name")
        .and_then(Value::as_str)
        .and_then(sanitize_attachment_file_name);
    if mime_type.trim().eq_ignore_ascii_case(PDF_MIME) {
        let attachment = PdfAttachment {
            file_id: file_id.to_owned(),
            file_size,
            file_name,
        };
        return if attachment.is_valid() {
            MessageAttachment::Pdf(attachment)
        } else {
            MessageAttachment::Unsupported
        };
    }
    let Some(mime) = ImageMime::parse(mime_type) else {
        return MessageAttachment::Unsupported;
    };
    let attachment = ImageAttachment {
        file_id: file_id.to_owned(),
        mime,
        file_size,
        file_name,
    };
    if attachment.is_valid() {
        MessageAttachment::Image(attachment)
    } else {
        MessageAttachment::Unsupported
    }
}

fn parse_voice_attachment(value: &Value, has_media_group_id: bool) -> MessageAttachment {
    if has_media_group_id {
        return MessageAttachment::Unsupported;
    }
    let Some(object) = value.as_object() else {
        return MessageAttachment::Unsupported;
    };
    let Some(file_id) = object
        .get("file_id")
        .and_then(Value::as_str)
        .filter(|id| is_valid_telegram_file_id(id))
    else {
        return MessageAttachment::Unsupported;
    };
    let Some(duration_secs) = object
        .get("duration")
        .and_then(Value::as_i64)
        .and_then(|duration| u32::try_from(duration).ok())
        .filter(|duration| (1..=MAX_VOICE_DURATION_SECS).contains(duration))
    else {
        return MessageAttachment::Unsupported;
    };
    let mime_ok = match object.get("mime_type") {
        None | Some(Value::Null) => true,
        Some(Value::String(mime_type)) => mime_type.trim().eq_ignore_ascii_case(VOICE_MIME),
        Some(_) => false,
    };
    if !mime_ok {
        return MessageAttachment::Unsupported;
    }
    let file_size = match object.get("file_size") {
        None | Some(Value::Null) => None,
        Some(value) => {
            let Some(size) = value.as_i64().and_then(|size| u64::try_from(size).ok()) else {
                return MessageAttachment::Unsupported;
            };
            if size == 0 || size > MAX_VOICE_REPORTED_FILE_SIZE {
                return MessageAttachment::Unsupported;
            }
            Some(size)
        }
    };
    let attachment = VoiceAttachment {
        file_id: file_id.to_owned(),
        file_size,
        duration_secs,
    };
    if attachment.is_valid() {
        MessageAttachment::Voice(attachment)
    } else {
        MessageAttachment::Unsupported
    }
}

fn validate_remote_file_path(path: &str) -> Result<(), ()> {
    if path.is_empty()
        || path.len() > MAX_REMOTE_FILE_PATH_BYTES
        || path.starts_with('/')
        || path.ends_with('/')
        || path.contains('\\')
        || path.contains("..")
        || path
            .chars()
            .any(|character| character.is_control() || character.is_whitespace())
    {
        return Err(());
    }
    for segment in path.split('/') {
        if segment.is_empty() || segment == "." || segment == ".." {
            return Err(());
        }
        if !segment
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
        {
            return Err(());
        }
    }
    Ok(())
}

fn scrub_telegram_error_secret(error: TelegramError, secret: &str) -> TelegramError {
    if secret.is_empty() {
        return error;
    }
    let scrub = |value: String| value.replace(secret, "[REDACTED]");
    match error {
        TelegramError::Request(message) => TelegramError::Request(scrub(message)),
        TelegramError::Api {
            error_code,
            description,
            retry_after,
        } => TelegramError::Api {
            error_code,
            description: scrub(description),
            retry_after,
        },
        TelegramError::InvalidResponse(message) => TelegramError::InvalidResponse(scrub(message)),
        TelegramError::InvalidRequest(message) => TelegramError::InvalidRequest(scrub(message)),
        other => other,
    }
}

fn parse_callback_query(update_id: i64, value: &Value) -> Result<Update, TelegramError> {
    let callback = value
        .as_object()
        .ok_or_else(|| invalid_update("callback_query is not an object"))?;
    let Some(callback_query_id) = callback
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| !id.trim().is_empty())
    else {
        // Without a callback query id there is nothing that can be answered;
        // skip the update safely instead of failing the whole poll batch.
        return Ok(Update::Unsupported { update_id });
    };
    let from_id = callback
        .get("from")
        .and_then(Value::as_object)
        .and_then(|from| from.get("id"))
        .and_then(Value::as_i64)
        .and_then(|id| u64::try_from(id).ok())
        .filter(|id| *id > 0);
    let data = callback
        .get("data")
        .and_then(Value::as_str)
        .map(str::to_owned);

    let (chat_id, message_id, chat_kind) = match callback.get("message") {
        None | Some(Value::Null) => (None, None, None),
        Some(message_value) => {
            let message = message_value
                .as_object()
                .ok_or_else(|| invalid_update("callback_query message is not an object"))?;
            let message_id = message.get("message_id").and_then(Value::as_i64);
            let chat = match message.get("chat") {
                None | Some(Value::Null) => None,
                Some(chat_value) => Some(
                    chat_value
                        .as_object()
                        .ok_or_else(|| invalid_update("callback_query chat is not an object"))?,
                ),
            };
            let chat_id = chat.and_then(|chat| chat.get("id")).and_then(Value::as_i64);
            let chat_kind =
                chat.map(|chat| map_chat_kind(chat.get("type").and_then(Value::as_str)));
            (chat_id, message_id, chat_kind)
        }
    };

    Ok(Update::CallbackQuery(CallbackQueryUpdate {
        update_id,
        callback_query_id: callback_query_id.to_owned(),
        from_id,
        chat_id,
        message_id,
        chat_kind,
        data,
    }))
}

fn map_chat_kind(value: Option<&str>) -> ChatKind {
    match value {
        Some("private") => ChatKind::Private,
        Some("group") => ChatKind::Group,
        Some("supergroup") => ChatKind::Supergroup,
        Some("channel") => ChatKind::Channel,
        _ => ChatKind::Unknown,
    }
}

/// Parses `stopped_message_generation` tolerantly into identifiers only.
///
/// A non-object payload becomes [`Update::Unsupported`]. Missing or malformed
/// chat/draft fields stay `None` so the pure ingress admission rejects the
/// update silently instead of failing the whole poll batch. Extra chat fields
/// and unknown update fields are ignored; no raw payload is retained.
fn parse_stopped_message_generation(update_id: i64, value: &Value) -> Update {
    let Some(object) = value.as_object() else {
        return Update::Unsupported { update_id };
    };
    let chat = object.get("chat").and_then(Value::as_object);
    let chat_id = chat.and_then(|chat| chat.get("id")).and_then(Value::as_i64);
    let chat_kind = chat
        .and_then(|chat| chat.get("type"))
        .and_then(Value::as_str)
        .map(|kind| map_chat_kind(Some(kind)));
    let draft_id = object.get("draft_id").and_then(Value::as_i64);
    let message_thread_id = object
        .get("message_thread_id")
        .and_then(Value::as_i64)
        .filter(|id| *id > 0);
    Update::StoppedMessageGeneration(StoppedGenerationUpdate {
        update_id,
        chat_id,
        chat_kind,
        draft_id,
        message_thread_id,
    })
}

fn invalid_update(reason: &'static str) -> TelegramError {
    TelegramError::InvalidResponse(format!("invalid getUpdates update: {reason}"))
}
