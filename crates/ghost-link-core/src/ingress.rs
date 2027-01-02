//! Pure ingress admission and command parsing for Telegram updates.
//!
//! This module performs no I/O and has no external dependencies. Every
//! incoming message update must pass through [`admit_update`] before its text
//! is parsed as a command or handed to any backend. Every callback query must
//! pass through [`admit_callback`] before its callback data is parsed or
//! acted upon. Both check the allowlist by numeric `from.id` first and
//! require a personal chat; message text and callback data are never stored in
//! rejection reasons and never logged here. Native draft-stop updates
//! (`stopped_message_generation`) have no `from.id`, so they pass through
//! [`admit_stopped_generation`], which requires a private chat whose numeric
//! `chat.id` is in the same allowlist and a positive `draft_id`.

use std::fmt;

use crate::attachment::MessageAttachment;

/// Maximum Telegram `callback_data` length in bytes.
pub const CALLBACK_DATA_MAX_BYTES: usize = 64;
/// Minimum length of a pending-action key embedded in callback data.
pub const PENDING_ACTION_KEY_MIN_LEN: usize = 16;
/// Maximum length of a pending-action key embedded in callback data.
pub const PENDING_ACTION_KEY_MAX_LEN: usize = 32;

/// Kind of Telegram chat an update came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatKind {
    /// A one-to-one chat between the user and the bot.
    Private,
    /// A small group chat.
    Group,
    /// A supergroup chat.
    Supergroup,
    /// A broadcast channel.
    Channel,
    /// An unrecognized or unavailable chat type.
    Unknown,
}

/// Message update reduced to the fields needed by ingress admission.
///
/// `from_id` is optional because some Telegram messages (for example channel
/// posts) have no sender. The manual [`fmt::Debug`] implementation redacts
/// `text` and the redacted attachment metadata so message content and file
/// identifiers cannot leak through formatting.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageUpdate {
    /// Telegram update identifier.
    pub update_id: i64,
    /// Optional positive Telegram `message_id` used for album ordering.
    pub message_id: Option<i64>,
    /// Optional bounded Telegram `media_group_id` for album collection.
    pub media_group_id: Option<String>,
    /// Numeric Telegram sender identifier, when present and valid.
    pub from_id: Option<u64>,
    /// Numeric Telegram chat identifier.
    pub chat_id: i64,
    /// Kind of chat the message was sent in.
    pub chat_kind: ChatKind,
    /// Message text or media caption, when present; never included in rejection reasons.
    pub text: Option<String>,
    /// Telegram `message.date` value as a Unix timestamp.
    pub message_date: i64,
    /// Optional image/PDF/voice attachment metadata or typed unsupported-media marker.
    pub attachment: Option<MessageAttachment>,
}

impl fmt::Debug for MessageUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageUpdate")
            .field("update_id", &self.update_id)
            .field("message_id", &self.message_id)
            .field("media_group_id", &self.media_group_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("chat_kind", &self.chat_kind)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("message_date", &self.message_date)
            .field("attachment", &self.attachment)
            .finish()
    }
}

/// Reason an incoming update was rejected by ingress admission.
///
/// Rejection reasons carry no message text and no sender or chat identifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RejectReason {
    /// The update had no usable numeric sender (`from.id`).
    MissingSender,
    /// The numeric sender is not in the configured allowlist.
    NotAllowlisted,
    /// The update did not come from a personal chat.
    NotPrivateChat,
}

impl fmt::Display for RejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingSender => "message has no sender",
            Self::NotAllowlisted => "sender is not allowlisted",
            Self::NotPrivateChat => "chat is not a private chat",
        })
    }
}

/// An update that passed ingress admission.
///
/// Fields are private so values can only be produced by [`admit_update`]
/// (within this crate). The manual [`fmt::Debug`] implementation redacts
/// `text` and attachment identifiers.
#[derive(Clone, PartialEq, Eq)]
pub struct AcceptedUpdate {
    update_id: i64,
    message_id: Option<i64>,
    media_group_id: Option<String>,
    from_id: u64,
    chat_id: i64,
    text: Option<String>,
    message_date: i64,
    attachment: Option<MessageAttachment>,
}

impl AcceptedUpdate {
    /// Telegram update identifier.
    pub const fn update_id(&self) -> i64 {
        self.update_id
    }

    /// Optional positive Telegram message identifier used for album ordering.
    pub const fn message_id(&self) -> Option<i64> {
        self.message_id
    }

    /// Optional validated Telegram media-group identifier for album grouping.
    pub fn media_group_id(&self) -> Option<&str> {
        self.media_group_id.as_deref()
    }

    /// Numeric Telegram sender identifier confirmed by the allowlist.
    pub const fn from_id(&self) -> u64 {
        self.from_id
    }

    /// Numeric Telegram private-chat identifier.
    pub const fn chat_id(&self) -> i64 {
        self.chat_id
    }

    /// Admitted message text, when present.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Telegram `message.date` value as a Unix timestamp.
    pub const fn message_date(&self) -> i64 {
        self.message_date
    }

    /// Attachment metadata or unsupported-media marker, when the message
    /// carried an attachment.
    pub fn attachment(&self) -> Option<&MessageAttachment> {
        self.attachment.as_ref()
    }

    /// Returns the supported single-image attachment metadata, when present.
    pub fn image_attachment(&self) -> Option<&crate::attachment::ImageAttachment> {
        match self.attachment() {
            Some(MessageAttachment::Image(attachment)) => Some(attachment),
            _ => None,
        }
    }

    /// Returns the supported single PDF document metadata, when present.
    pub fn pdf_attachment(&self) -> Option<&crate::attachment::PdfAttachment> {
        match self.attachment() {
            Some(MessageAttachment::Pdf(attachment)) => Some(attachment),
            _ => None,
        }
    }

    /// Returns the supported single voice message metadata, when present.
    pub fn voice_attachment(&self) -> Option<&crate::attachment::VoiceAttachment> {
        match self.attachment() {
            Some(MessageAttachment::Voice(attachment)) => Some(attachment),
            _ => None,
        }
    }

    /// Returns the supported image attachment metadata list for a single image
    /// or an album, when present.
    pub fn image_attachments(&self) -> Option<&[crate::attachment::ImageAttachment]> {
        self.attachment().and_then(MessageAttachment::images)
    }

    /// Returns safe metadata items for persistence (empty for unsupported).
    pub fn stored_attachments(&self) -> Vec<crate::attachment::MediaAttachment> {
        match self.attachment() {
            Some(MessageAttachment::Image(attachment)) => {
                vec![crate::attachment::MediaAttachment::Image(
                    attachment.clone(),
                )]
            }
            Some(MessageAttachment::Pdf(attachment)) => {
                vec![crate::attachment::MediaAttachment::Pdf(attachment.clone())]
            }
            Some(MessageAttachment::Voice(attachment)) => {
                vec![crate::attachment::MediaAttachment::Voice(
                    attachment.clone(),
                )]
            }
            Some(MessageAttachment::Album(attachments)) => attachments
                .iter()
                .cloned()
                .map(crate::attachment::MediaAttachment::Image)
                .collect(),
            Some(MessageAttachment::Unsupported) | None => Vec::new(),
        }
    }

    /// Parses a supported slash command from the admitted message text.
    ///
    /// Returns `None` for malformed, unknown, or plain-text input. Messages
    /// carrying any attachment never execute slash commands from their caption
    /// and therefore always return `None`. Use [`Self::command_parse`] when the
    /// caller must distinguish an invalid command from ordinary plain text.
    pub fn command(&self) -> Option<Command> {
        match self.command_parse() {
            CommandParse::Command(command) => Some(command),
            CommandParse::Invalid(_) | CommandParse::PlainText => None,
        }
    }

    /// Parses admitted message text into a command, an invalid command, or
    /// plain text.
    ///
    /// Messages carrying any attachment (supported image, PDF, voice, album,
    /// or unsupported-media marker) always return [`CommandParse::PlainText`]
    /// so captions are never executed as slash commands. This never returns
    /// raw message text in errors.
    pub fn command_parse(&self) -> CommandParse {
        if self.attachment.is_some() {
            return CommandParse::PlainText;
        }
        match self.text() {
            Some(text) => parse_command_input(text),
            None => CommandParse::PlainText,
        }
    }
}

impl fmt::Debug for AcceptedUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcceptedUpdate")
            .field("update_id", &self.update_id)
            .field("message_id", &self.message_id)
            .field("media_group_id", &self.media_group_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("message_date", &self.message_date)
            .field("attachment", &self.attachment)
            .finish()
    }
}

/// Result of checking an update against ingress policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Admission {
    /// The update is from an allowlisted user in a private chat.
    Accepted(AcceptedUpdate),
    /// The update must be dropped silently.
    Rejected(RejectReason),
}

/// Applies allowlist and private-chat admission to a message update.
///
/// Rules, in order:
///
/// 1. Missing `from_id` is rejected with [`RejectReason::MissingSender`].
/// 2. A sender not present in `allowed_user_ids` is rejected with
///    [`RejectReason::NotAllowlisted`]. This is checked before the chat kind
///    so unknown senders in groups learn nothing and never reach parsing.
/// 3. Any chat other than [`ChatKind::Private`] is rejected with
///    [`RejectReason::NotPrivateChat`].
/// 4. Otherwise the safe fields are returned in [`AcceptedUpdate`].
///
/// This function does not parse commands, log, or inspect message text.
pub fn admit_update(update: &MessageUpdate, allowed_user_ids: &[u64]) -> Admission {
    let Some(from_id) = update.from_id else {
        return Admission::Rejected(RejectReason::MissingSender);
    };
    if !allowed_user_ids.contains(&from_id) {
        return Admission::Rejected(RejectReason::NotAllowlisted);
    }
    if update.chat_kind != ChatKind::Private {
        return Admission::Rejected(RejectReason::NotPrivateChat);
    }
    Admission::Accepted(AcceptedUpdate {
        update_id: update.update_id,
        message_id: update.message_id,
        media_group_id: update
            .media_group_id
            .clone()
            .filter(|group_id| crate::attachment::is_valid_media_group_id(group_id)),
        from_id,
        chat_id: update.chat_id,
        text: update.text.clone(),
        message_date: update.message_date,
        attachment: update.attachment.clone(),
    })
}

/// Callback action selectable from an inline keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackAction {
    /// Queue the prompt behind the currently active run.
    Queue,
    /// Interrupt the active run and send the prompt next.
    InterruptAndSend,
    /// Allow the permission request exactly once.
    PermissionOnce,
    /// Open the Always-rule confirmation (does not decide yet).
    PermissionAlways,
    /// Deny the permission request.
    PermissionDeny,
    /// Confirm saving the Always rule.
    PermissionAlwaysConfirm,
    /// Deny/cancel the Always-rule confirmation (rejects the request).
    PermissionAlwaysDeny,
    /// Select one option of the current form field.
    FormOption,
    /// Cancel the current form.
    FormCancel,
    /// Confirm sending a stale message anyway.
    StaleMessageConfirm,
    /// Discard a stale message without executing it.
    StaleMessageDiscard,
}

/// Final OpenCode permission decision represented by a callback action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionDecisionChoice {
    /// Allow this single request.
    Once,
    /// Allow and save the project-scoped rule.
    Always,
    /// Reject the request.
    Reject,
}

/// Error returned when a pending-action key cannot be encoded in callback data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CallbackDataError;

impl fmt::Display for CallbackDataError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("callback data requires a 16-32 character lowercase hex key")
    }
}

impl std::error::Error for CallbackDataError {}

impl CallbackAction {
    /// Compact callback data prefix for this action.
    pub const fn prefix(self) -> &'static str {
        match self {
            Self::Queue => "q",
            Self::InterruptAndSend => "x",
            Self::PermissionOnce => "po",
            Self::PermissionAlways => "pa",
            Self::PermissionDeny => "pd",
            Self::PermissionAlwaysConfirm => "ya",
            Self::PermissionAlwaysDeny => "yn",
            Self::FormOption => "fo",
            Self::FormCancel => "fc",
            Self::StaleMessageConfirm => "sa",
            Self::StaleMessageDiscard => "sd",
        }
    }

    /// Whether this action belongs to the busy-session Queue / Interrupt UI.
    pub const fn is_busy_choice(self) -> bool {
        matches!(self, Self::Queue | Self::InterruptAndSend)
    }

    /// Whether this action belongs to the permission confirmation UI.
    pub const fn is_permission(self) -> bool {
        matches!(
            self,
            Self::PermissionOnce
                | Self::PermissionAlways
                | Self::PermissionDeny
                | Self::PermissionAlwaysConfirm
                | Self::PermissionAlwaysDeny
        )
    }

    /// Whether this action belongs to the form/question UI.
    pub const fn is_form(self) -> bool {
        matches!(self, Self::FormOption | Self::FormCancel)
    }

    /// Whether this action belongs to the stale-message confirmation UI.
    pub const fn is_stale_message(self) -> bool {
        matches!(self, Self::StaleMessageConfirm | Self::StaleMessageDiscard)
    }

    /// Final OpenCode decision represented by this action, when it decides.
    ///
    /// [`Self::PermissionAlways`] only opens the Always-rule confirmation and
    /// therefore has no final decision; busy-session actions return `None` too.
    pub const fn permission_decision(self) -> Option<PermissionDecisionChoice> {
        match self {
            Self::PermissionOnce => Some(PermissionDecisionChoice::Once),
            Self::PermissionAlwaysConfirm => Some(PermissionDecisionChoice::Always),
            Self::PermissionDeny | Self::PermissionAlwaysDeny => {
                Some(PermissionDecisionChoice::Reject)
            }
            Self::PermissionAlways
            | Self::Queue
            | Self::InterruptAndSend
            | Self::FormOption
            | Self::FormCancel
            | Self::StaleMessageConfirm
            | Self::StaleMessageDiscard => None,
        }
    }

    /// Builds compact callback data (`<prefix>:<key>`).
    ///
    /// The key must be 16–32 lowercase ASCII hex characters, so the resulting
    /// callback data is at most 34 bytes and always within Telegram's 64-byte
    /// limit. [`Self::FormOption`] also requires an option index and must use
    /// [`Self::form_option_callback_data`] instead.
    ///
    /// # Errors
    ///
    /// Returns [`CallbackDataError`] when `key` is not valid lowercase hex of
    /// the required length, or when called for [`Self::FormOption`].
    pub fn callback_data(self, key: &str) -> Result<String, CallbackDataError> {
        if self == Self::FormOption {
            return Err(CallbackDataError);
        }
        validate_pending_key(key)?;
        Ok(format!("{}:{key}", self.prefix()))
    }

    /// Builds compact callback data for a form option (`fo:<key>:<index>`).
    ///
    /// The key must be 16–32 lowercase ASCII hex characters and the option
    /// index is a canonical decimal in `0..=9999`, keeping the result within
    /// Telegram's 64-byte callback-data limit.
    ///
    /// # Errors
    ///
    /// Returns [`CallbackDataError`] for an invalid key or option index.
    pub fn form_option_callback_data(
        key: &str,
        option_index: usize,
    ) -> Result<String, CallbackDataError> {
        validate_pending_key(key)?;
        if option_index > MAX_FORM_OPTION_INDEX {
            return Err(CallbackDataError);
        }
        let data = format!("fo:{key}:{option_index}");
        if data.len() > CALLBACK_DATA_MAX_BYTES {
            return Err(CallbackDataError);
        }
        Ok(data)
    }

    /// Parses compact callback data produced by [`Self::callback_data`] or
    /// [`Self::form_option_callback_data`].
    ///
    /// Returns `(action, key, option_index)`. The option index is present only
    /// for [`Self::FormOption`]. Returns `None` for malformed data, unknown
    /// action prefixes, uppercase keys, wrong key lengths, non-canonical
    /// option indices, or data longer than [`CALLBACK_DATA_MAX_BYTES`].
    pub fn parse_callback_data(data: &str) -> Option<(Self, String, Option<usize>)> {
        if data.is_empty() || data.len() > CALLBACK_DATA_MAX_BYTES {
            return None;
        }
        let (prefix, rest) = data.split_once(':')?;
        if prefix == "fo" {
            let (key, index) = rest.split_once(':')?;
            validate_pending_key(key).ok()?;
            let index = parse_form_option_index(index)?;
            return Some((Self::FormOption, key.to_owned(), Some(index)));
        }
        validate_pending_key(rest).ok()?;
        let action = match prefix {
            "q" => Self::Queue,
            "x" => Self::InterruptAndSend,
            "po" => Self::PermissionOnce,
            "pa" => Self::PermissionAlways,
            "pd" => Self::PermissionDeny,
            "ya" => Self::PermissionAlwaysConfirm,
            "yn" => Self::PermissionAlwaysDeny,
            "fc" => Self::FormCancel,
            "sa" => Self::StaleMessageConfirm,
            "sd" => Self::StaleMessageDiscard,
            _ => return None,
        };
        Some((action, rest.to_owned(), None))
    }
}

/// Returns whether a message timestamp is stale relative to `now`.
///
/// A message is stale only when it is older than `stale_after_secs` seconds
/// strictly (`now - message_date > stale_after_secs`). A message exactly at the
/// threshold and future timestamps (clock skew) are not stale. Arithmetic is
/// done in `i128`, so extreme timestamps cannot overflow.
pub fn is_message_stale(message_date: i64, now: i64, stale_after_secs: u64) -> bool {
    if message_date >= now {
        return false;
    }
    i128::from(now) - i128::from(message_date) > i128::from(stale_after_secs)
}

/// Largest option index representable in compact form callback data.
pub const MAX_FORM_OPTION_INDEX: usize = 9999;

fn parse_form_option_index(value: &str) -> Option<usize> {
    if value.is_empty() || value.len() > 4 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if value.len() > 1 && value.starts_with('0') {
        return None;
    }
    value.parse::<usize>().ok()
}

fn validate_pending_key(key: &str) -> Result<(), CallbackDataError> {
    let valid_length =
        (PENDING_ACTION_KEY_MIN_LEN..=PENDING_ACTION_KEY_MAX_LEN).contains(&key.len());
    let valid_chars = key
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
    if valid_length && valid_chars {
        Ok(())
    } else {
        Err(CallbackDataError)
    }
}

/// Callback query update reduced to the fields needed for ingress admission.
///
/// `from_id` and the message location fields are optional because Telegram
/// callback queries may omit a message or sender. The manual [`fmt::Debug`]
/// implementation redacts `data` so callback payloads cannot leak through
/// formatting.
#[derive(Clone, PartialEq, Eq)]
pub struct CallbackQueryUpdate {
    /// Telegram update identifier.
    pub update_id: i64,
    /// Telegram callback query identifier used for `answerCallbackQuery`.
    pub callback_query_id: String,
    /// Numeric Telegram sender identifier, when present and valid.
    pub from_id: Option<u64>,
    /// Numeric chat identifier from the callback message, when present.
    pub chat_id: Option<i64>,
    /// Telegram message identifier carrying the inline keyboard, when present.
    pub message_id: Option<i64>,
    /// Chat kind from the callback message, when present.
    pub chat_kind: Option<ChatKind>,
    /// Opaque callback data, when present; never included in rejection reasons.
    pub data: Option<String>,
}

impl fmt::Debug for CallbackQueryUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CallbackQueryUpdate")
            .field("update_id", &self.update_id)
            .field("callback_query_id", &self.callback_query_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("message_id", &self.message_id)
            .field("chat_kind", &self.chat_kind)
            .field("data", &self.data.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Reason an incoming callback query was rejected by ingress admission.
///
/// Rejection reasons never include callback data, keys, or user/chat IDs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackRejectReason {
    /// The callback query had no usable numeric sender (`from.id`).
    MissingSender,
    /// The numeric sender is not in the configured allowlist.
    NotAllowlisted,
    /// The callback query did not come from a personal chat.
    NotPrivateChat,
    /// The callback query had no associated chat/message.
    MissingChat,
    /// The callback data is missing, too long, or not a supported `<prefix>:<key>` action.
    MalformedData,
}

impl fmt::Display for CallbackRejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingSender => "callback query has no sender",
            Self::NotAllowlisted => "sender is not allowlisted",
            Self::NotPrivateChat => "callback chat is not a private chat",
            Self::MissingChat => "callback query has no chat",
            Self::MalformedData => "callback data is malformed",
        })
    }
}

/// A callback query that passed ingress admission.
///
/// Fields are private so values can only be produced by [`admit_callback`]
/// within this crate. The manual [`fmt::Debug`] implementation redacts the
/// pending-action key.
#[derive(Clone, PartialEq, Eq)]
pub struct AcceptedCallback {
    callback_query_id: String,
    from_id: u64,
    chat_id: i64,
    message_id: Option<i64>,
    action: CallbackAction,
    key: String,
    option_index: Option<usize>,
}

impl AcceptedCallback {
    /// Telegram callback query identifier for `answerCallbackQuery`.
    pub fn callback_query_id(&self) -> &str {
        &self.callback_query_id
    }

    /// Numeric Telegram sender identifier confirmed by the allowlist.
    pub const fn from_id(&self) -> u64 {
        self.from_id
    }

    /// Numeric Telegram private-chat identifier.
    pub const fn chat_id(&self) -> i64 {
        self.chat_id
    }

    /// Telegram message identifier carrying the keyboard, when present.
    pub const fn message_id(&self) -> Option<i64> {
        self.message_id
    }

    /// Parsed user choice from the callback data.
    pub const fn action(&self) -> CallbackAction {
        self.action
    }

    /// Pending-action key from the callback data.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Option index from a [`CallbackAction::FormOption`] callback.
    pub const fn option_index(&self) -> Option<usize> {
        self.option_index
    }
}

impl fmt::Debug for AcceptedCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcceptedCallback")
            .field("callback_query_id", &self.callback_query_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("message_id", &self.message_id)
            .field("action", &self.action)
            .field("key", &"[REDACTED]")
            .field("option_index", &self.option_index)
            .finish()
    }
}

/// Result of checking a callback query against ingress policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CallbackAdmission {
    /// The callback is from an allowlisted user in a private chat with valid data.
    Accepted(AcceptedCallback),
    /// The callback must be dropped silently.
    Rejected(CallbackRejectReason),
}

/// Applies allowlist, private-chat, and callback-data admission to a callback query.
///
/// Rules, in order:
///
/// 1. Missing `from_id` is rejected with [`CallbackRejectReason::MissingSender`].
/// 2. A sender not present in `allowed_user_ids` is rejected with
///    [`CallbackRejectReason::NotAllowlisted`]. This is checked before chat or
///    callback data so unknown senders learn nothing and never reach parsing.
/// 3. A callback without `chat_id` is rejected with
///    [`CallbackRejectReason::MissingChat`]; a non-private chat is rejected with
///    [`CallbackRejectReason::NotPrivateChat`].
/// 4. Missing, empty, overlong (more than [`CALLBACK_DATA_MAX_BYTES`] bytes), or
///    malformed callback data is rejected with
///    [`CallbackRejectReason::MalformedData`].
/// 5. Otherwise the parsed action and pending-action key are returned in
///    [`AcceptedCallback`].
///
/// This function does not log or inspect any secret/prompt content.
pub fn admit_callback(query: &CallbackQueryUpdate, allowed_user_ids: &[u64]) -> CallbackAdmission {
    let Some(from_id) = query.from_id else {
        return CallbackAdmission::Rejected(CallbackRejectReason::MissingSender);
    };
    if !allowed_user_ids.contains(&from_id) {
        return CallbackAdmission::Rejected(CallbackRejectReason::NotAllowlisted);
    }
    let Some(chat_id) = query.chat_id else {
        return CallbackAdmission::Rejected(CallbackRejectReason::MissingChat);
    };
    if query.chat_kind != Some(ChatKind::Private) {
        return CallbackAdmission::Rejected(CallbackRejectReason::NotPrivateChat);
    }
    let Some(data) = query.data.as_deref() else {
        return CallbackAdmission::Rejected(CallbackRejectReason::MalformedData);
    };
    let Some((action, key, option_index)) = CallbackAction::parse_callback_data(data) else {
        return CallbackAdmission::Rejected(CallbackRejectReason::MalformedData);
    };
    CallbackAdmission::Accepted(AcceptedCallback {
        callback_query_id: query.callback_query_id.clone(),
        from_id,
        chat_id,
        message_id: query.message_id,
        action,
        key,
        option_index,
    })
}

/// Stopped-generation update reduced to the fields needed for ingress admission.
///
/// Telegram sends `stopped_message_generation` when the user presses the draft
/// Stop button. The update carries no `from.id`; in a private chat `chat.id` is
/// the user's numeric Telegram identifier. Missing or malformed fields are
/// represented as `None` so admission can reject them silently. The manual
/// [`fmt::Debug`] implementation prints identifiers and chat kind only.
#[derive(Clone, PartialEq, Eq)]
pub struct StoppedGenerationUpdate {
    /// Telegram update identifier.
    pub update_id: i64,
    /// Numeric chat identifier from the update's `chat` object, when present.
    pub chat_id: Option<i64>,
    /// Chat kind from the update's `chat.type`, when present.
    pub chat_kind: Option<ChatKind>,
    /// Positive draft identifier requested to be stopped, when present.
    pub draft_id: Option<i64>,
    /// Optional Telegram message thread identifier, when positive.
    pub message_thread_id: Option<i64>,
}

impl fmt::Debug for StoppedGenerationUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoppedGenerationUpdate")
            .field("update_id", &self.update_id)
            .field("chat_id", &self.chat_id)
            .field("chat_kind", &self.chat_kind)
            .field("draft_id", &self.draft_id)
            .field("message_thread_id", &self.message_thread_id)
            .finish()
    }
}

/// Reason a stopped-generation update was rejected by ingress admission.
///
/// Rejection reasons never include identifiers, draft contents, or raw update
/// payloads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StoppedGenerationRejectReason {
    /// The update had no usable positive numeric `chat.id`.
    MissingChat,
    /// The numeric `chat.id` is not in the configured allowlist.
    NotAllowlisted,
    /// The update did not come from a personal chat.
    NotPrivateChat,
    /// The update had no usable positive `draft_id`.
    InvalidDraftId,
}

impl fmt::Display for StoppedGenerationRejectReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::MissingChat => "stopped generation update has no usable chat id",
            Self::NotAllowlisted => "stopped generation chat is not allowlisted",
            Self::NotPrivateChat => "stopped generation chat is not a private chat",
            Self::InvalidDraftId => "stopped generation draft id is missing or not positive",
        })
    }
}

/// A stopped-generation update that passed ingress admission.
///
/// Fields are private so values can only be produced by
/// [`admit_stopped_generation`] within this crate.
#[derive(Clone, PartialEq, Eq)]
pub struct AcceptedStoppedGeneration {
    update_id: i64,
    chat_id: i64,
    draft_id: i64,
    message_thread_id: Option<i64>,
}

impl AcceptedStoppedGeneration {
    /// Telegram update identifier.
    pub const fn update_id(&self) -> i64 {
        self.update_id
    }

    /// Numeric Telegram private-chat identifier confirmed by the allowlist.
    pub const fn chat_id(&self) -> i64 {
        self.chat_id
    }

    /// Positive draft identifier requested to be stopped.
    pub const fn draft_id(&self) -> i64 {
        self.draft_id
    }

    /// Optional positive Telegram message thread identifier.
    pub const fn message_thread_id(&self) -> Option<i64> {
        self.message_thread_id
    }
}

impl fmt::Debug for AcceptedStoppedGeneration {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcceptedStoppedGeneration")
            .field("update_id", &self.update_id)
            .field("chat_id", &self.chat_id)
            .field("draft_id", &self.draft_id)
            .field("message_thread_id", &self.message_thread_id)
            .finish()
    }
}

/// Result of checking a stopped-generation update against ingress policy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoppedGenerationAdmission {
    /// The update targets an allowlisted private chat with a valid draft id.
    Accepted(AcceptedStoppedGeneration),
    /// The update must be dropped silently.
    Rejected(StoppedGenerationRejectReason),
}

/// Applies allowlist, private-chat, and draft-id admission to a stopped update.
///
/// Telegram's `stopped_message_generation` update has no `from.id`, so
/// authorization relies on the numeric `chat.id` of a strictly private chat
/// being present in `allowed_user_ids` (in a private chat that ID is the user's
/// Telegram ID). Rules, in order:
///
/// 1. A missing `chat` identifier is rejected with
///    [`StoppedGenerationRejectReason::MissingChat`].
/// 2. Any chat other than [`ChatKind::Private`] (group, supergroup, channel,
///    unknown, or missing type) is rejected with
///    [`StoppedGenerationRejectReason::NotPrivateChat`].
/// 3. A non-positive private `chat.id` is rejected with
///    [`StoppedGenerationRejectReason::MissingChat`].
/// 4. A `chat.id` not present in `allowed_user_ids` is rejected with
///    [`StoppedGenerationRejectReason::NotAllowlisted`].
/// 5. A missing or non-positive `draft_id` is rejected with
///    [`StoppedGenerationRejectReason::InvalidDraftId`].
/// 6. Otherwise the safe fields are returned in [`AcceptedStoppedGeneration`].
///
/// This function does not log, inspect message content, or call any backend.
pub fn admit_stopped_generation(
    update: &StoppedGenerationUpdate,
    allowed_user_ids: &[u64],
) -> StoppedGenerationAdmission {
    let Some(chat_id) = update.chat_id else {
        return StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::MissingChat);
    };
    if update.chat_kind != Some(ChatKind::Private) {
        return StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::NotPrivateChat);
    }
    if chat_id <= 0 {
        return StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::MissingChat);
    }
    let Ok(chat_user_id) = u64::try_from(chat_id) else {
        return StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::MissingChat);
    };
    if !allowed_user_ids.contains(&chat_user_id) {
        return StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::NotAllowlisted);
    }
    let Some(draft_id) = update.draft_id.filter(|id| *id > 0) else {
        return StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::InvalidDraftId);
    };
    StoppedGenerationAdmission::Accepted(AcceptedStoppedGeneration {
        update_id: update.update_id,
        chat_id,
        draft_id,
        message_thread_id: update.message_thread_id,
    })
}

/// Commands supported by the dialogue handler.
#[derive(Clone, PartialEq, Eq)]
pub enum Command {
    /// `/start`
    Start,
    /// `/help`
    Help,
    /// `/new`
    New,
    /// `/projects`
    Projects,
    /// `/project <name>` with a syntactically valid project-name argument.
    Project(String),
    /// `/status`
    Status,
    /// `/sessions`
    Sessions,
    /// `/resume <session-id>` with a syntactically valid session ID.
    Resume(String),
    /// `/alias <name> [<session-id>]` with a validated alias and optional target session ID.
    Alias(String, Option<String>),
    /// `/aliases`
    Aliases,
    /// `/unalias <name>` with a validated alias.
    Unalias(String),
    /// `/models`
    Models,
    /// `/model <provider/model[#variant]>` with a syntactically valid model reference.
    Model(String),
    /// `/variant <name>` with a syntactically valid model variant.
    Variant(String),
    /// `/cancel` (with `/stop` as an alias)
    Cancel,
    /// `/mode` (show current mode) or `/mode <pult|bridge>` (switch mode).
    Mode(Option<ModeArg>),
}

/// Validated `/mode` argument.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModeArg {
    /// Telegram control-panel mode (the default).
    Pult,
    /// Bridge mode that forwards chat input to a bound OpenCode session.
    Bridge,
}

impl ModeArg {
    /// Returns the canonical lowercase wire value.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pult => "pult",
            Self::Bridge => "bridge",
        }
    }

    /// Parses an exact lowercase `pult` or `bridge` argument.
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "pult" => Some(Self::Pult),
            "bridge" => Some(Self::Bridge),
            _ => None,
        }
    }
}

impl fmt::Debug for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Mode(None) => f.write_str("/mode"),
            Self::Mode(Some(mode)) => write!(f, "/mode({})", mode.as_str()),
            _ if self.argument().is_some() => {
                write!(f, "{}([REDACTED])", self.kind().as_str())
            }
            _ => f.write_str(self.kind().as_str()),
        }
    }
}

impl Command {
    /// Returns the canonical slash-prefixed command text.
    pub const fn as_str(&self) -> &'static str {
        self.kind().as_str()
    }

    /// Returns the validated command argument for commands that take one.
    pub fn argument(&self) -> Option<&str> {
        match self {
            Self::Project(name)
            | Self::Resume(name)
            | Self::Alias(name, _)
            | Self::Unalias(name)
            | Self::Model(name)
            | Self::Variant(name) => Some(name),
            Self::Mode(mode) => mode.map(ModeArg::as_str),
            _ => None,
        }
    }

    /// Returns the argument-free command kind.
    pub const fn kind(&self) -> CommandKind {
        match self {
            Self::Start => CommandKind::Start,
            Self::Help => CommandKind::Help,
            Self::New => CommandKind::New,
            Self::Projects => CommandKind::Projects,
            Self::Project(_) => CommandKind::Project,
            Self::Status => CommandKind::Status,
            Self::Sessions => CommandKind::Sessions,
            Self::Resume(_) => CommandKind::Resume,
            Self::Alias(_, _) => CommandKind::Alias,
            Self::Aliases => CommandKind::Aliases,
            Self::Unalias(_) => CommandKind::Unalias,
            Self::Models => CommandKind::Models,
            Self::Model(_) => CommandKind::Model,
            Self::Variant(_) => CommandKind::Variant,
            Self::Cancel => CommandKind::Cancel,
            Self::Mode(_) => CommandKind::Mode,
        }
    }
}

/// Argument-free command kind used for diagnostics and usage replies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandKind {
    /// `/start`
    Start,
    /// `/help`
    Help,
    /// `/new`
    New,
    /// `/projects`
    Projects,
    /// `/project`
    Project,
    /// `/status`
    Status,
    /// `/sessions`
    Sessions,
    /// `/resume`
    Resume,
    /// `/alias`
    Alias,
    /// `/aliases`
    Aliases,
    /// `/unalias`
    Unalias,
    /// `/models`
    Models,
    /// `/model`
    Model,
    /// `/variant`
    Variant,
    /// `/cancel` / `/stop`
    Cancel,
    /// `/mode`
    Mode,
}

impl CommandKind {
    /// Returns the canonical slash-prefixed command text.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "/start",
            Self::Help => "/help",
            Self::New => "/new",
            Self::Projects => "/projects",
            Self::Project => "/project",
            Self::Status => "/status",
            Self::Sessions => "/sessions",
            Self::Resume => "/resume",
            Self::Alias => "/alias",
            Self::Aliases => "/aliases",
            Self::Unalias => "/unalias",
            Self::Models => "/models",
            Self::Model => "/model",
            Self::Variant => "/variant",
            Self::Cancel => "/cancel",
            Self::Mode => "/mode",
        }
    }
}

/// Reason command-like text could not be parsed into a valid [`Command`].
///
/// Errors never carry raw arguments or message text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandError {
    /// The command token is not a supported lowercase command.
    UnknownCommand,
    /// A no-argument command or a one-argument command received extra tokens.
    UnexpectedArguments(CommandKind),
    /// A command that requires an argument received none.
    MissingArgument(CommandKind),
    /// A command argument failed syntax validation.
    InvalidArgument(CommandKind),
}

/// Result of parsing admitted message text as a command or plain text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandParse {
    /// A valid supported command with optional validated argument.
    Command(Command),
    /// The message is command-like but malformed, unknown, or has invalid arguments.
    Invalid(CommandError),
    /// The message is ordinary plain text, not slash-command input.
    PlainText,
}

/// Maximum accepted `/resume` session-ID length in characters.
pub const MAX_SESSION_ID_CHARS: usize = 128;

/// Maximum length of a session alias in ASCII bytes.
pub const MAX_ALIAS_CHARS: usize = 32;

/// Maximum accepted `/project` project-name argument length in characters.
pub const MAX_PROJECT_ARG_CHARS: usize = 64;

/// Maximum accepted `/model` argument length in characters
/// (`provider/model` or `provider/model#variant`).
pub const MAX_MODEL_ARG_CHARS: usize = 256;

/// Maximum accepted model provider identifier length in characters.
pub const MAX_MODEL_PROVIDER_CHARS: usize = 128;

/// Maximum accepted model identifier length in characters.
pub const MAX_MODEL_ID_CHARS: usize = 256;

/// Maximum accepted model variant length in characters.
pub const MAX_MODEL_VARIANT_CHARS: usize = 64;

/// Reserved lowercase variant name that resets the model to its default variant.
pub const DEFAULT_MODEL_VARIANT: &str = "default";

/// Returns whether `value` is a syntactically safe session ID.
///
/// Safe session IDs are 1-128 ASCII alphanumeric, underscore, or hyphen
/// characters. They are safe as a single URL path segment and never contain
/// path separators or dots.
pub fn is_valid_session_id(value: &str) -> bool {
    let length = value.len();
    (1..=MAX_SESSION_ID_CHARS).contains(&length)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

/// Returns whether `value` is a syntactically valid session alias.
///
/// Aliases are exactly `[a-z0-9][a-z0-9_-]{0,31}`: 1–32 ASCII bytes whose
/// first byte is a lowercase letter or digit and whose remaining bytes are
/// lowercase letters, digits, `_`, or `-`. Uppercase letters, leading
/// separators, whitespace, slashes, and longer values are rejected.
pub fn is_valid_alias(value: &str) -> bool {
    let bytes = value.as_bytes();
    if !(1..=MAX_ALIAS_CHARS).contains(&bytes.len()) {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_lowercase() || first.is_ascii_digit()) {
        return false;
    }
    bytes[1..].iter().all(|byte| {
        byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'_' || *byte == b'-'
    })
}

/// Returns whether `value` is a syntactically acceptable `/project` argument.
///
/// Project names are 1-64 non-whitespace characters and must not look like a
/// filesystem path or traversal sequence. Trusted configuration lookup happens
/// separately; this check only rejects malformed input before lookup.
pub fn is_valid_project_name_arg(value: &str) -> bool {
    let length = value.chars().count();
    if !(1..=MAX_PROJECT_ARG_CHARS).contains(&length) {
        return false;
    }
    if value.starts_with('.') || value.contains("..") {
        return false;
    }
    !value.chars().any(|character| {
        character.is_whitespace() || character.is_control() || character == '/' || character == '\\'
    })
}

/// Returns whether `value` is a syntactically safe model provider identifier.
///
/// Provider IDs are 1–128 ASCII letters, digits, `.`, `_`, or `-`, without a
/// leading `.` or a `..` sequence. They are used only for catalog lookup and
/// JSON payloads, never as URL paths or filesystem paths.
pub fn is_valid_model_provider_id(value: &str) -> bool {
    let length = value.len();
    if !(1..=MAX_MODEL_PROVIDER_CHARS).contains(&length) {
        return false;
    }
    if value.starts_with('.') || value.contains("..") {
        return false;
    }
    value
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Returns whether `value` is a syntactically safe OpenCode model identifier.
///
/// Model IDs are 1–256 ASCII letters, digits, `.`, `_`, `-`, `/`, `:`, or `@`.
/// They must not start with `.` or `/`, end with `/`, or contain `..` or `//`.
/// Slashes allow provider-qualified model IDs such as
/// `anthropic/claude-sonnet-4`; colons and `@` allow tags and dated variants
/// such as `llama3:8b` or `model@2025`.
pub fn is_valid_model_id(value: &str) -> bool {
    let length = value.len();
    if !(1..=MAX_MODEL_ID_CHARS).contains(&length) {
        return false;
    }
    if value.starts_with('.')
        || value.starts_with('/')
        || value.ends_with('/')
        || value.contains("..")
        || value.contains("//")
    {
        return false;
    }
    value.bytes().all(|byte| {
        byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-' | b'/' | b':' | b'@')
    })
}

/// Returns whether `value` is a syntactically safe model variant.
///
/// Variants are 1–64 ASCII letters, digits, `.`, `_`, or `-` (for example
/// `low`, `medium`, or `high`).
pub fn is_valid_model_variant(value: &str) -> bool {
    let length = value.len();
    (1..=MAX_MODEL_VARIANT_CHARS).contains(&length)
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

/// Splits and validates a `provider/model[#variant]` reference.
///
/// The optional variant is separated by a single `#`; a missing `#` yields
/// `None` for the variant, while an empty variant, an extra `#`, or an invalid
/// variant rejects the whole reference. The base reference is split at the
/// first `/`: the provider ID uses [`is_valid_model_provider_id`] and the model
/// ID uses [`is_valid_model_id`], so a model ID may itself contain `/`. The
/// variant uses [`is_valid_model_variant`]. The whole argument, including any
/// variant, is bounded by [`MAX_MODEL_ARG_CHARS`]. No whitespace, control
/// characters, URLs, query strings, or path traversal sequences are accepted.
pub fn split_model_reference(value: &str) -> Option<(&str, &str, Option<&str>)> {
    if value.len() > MAX_MODEL_ARG_CHARS {
        return None;
    }
    let (base, variant) = match value.split_once('#') {
        Some((base, variant)) => {
            if !is_valid_model_variant(variant) {
                return None;
            }
            (base, Some(variant))
        }
        None => (value, None),
    };
    let (provider, model) = base.split_once('/')?;
    if !is_valid_model_provider_id(provider) || !is_valid_model_id(model) {
        return None;
    }
    Some((provider, model, variant))
}

/// Splits and validates a plain `provider/model` reference without a variant.
///
/// The reference is split at the first `/`: the provider ID uses
/// [`is_valid_model_provider_id`] and the model ID uses [`is_valid_model_id`],
/// so a model ID may itself contain `/`. A `#variant` suffix is rejected here;
/// use [`split_model_reference`] to parse both forms. The whole argument is
/// bounded by [`MAX_MODEL_ARG_CHARS`]. No whitespace, control characters, URLs,
/// query strings, or path traversal sequences are accepted.
pub fn split_model_arg(value: &str) -> Option<(&str, &str)> {
    let (provider, model, variant) = split_model_reference(value)?;
    if variant.is_some() {
        return None;
    }
    Some((provider, model))
}

/// Returns whether `value` is a syntactically acceptable `/model` argument.
///
/// The accepted format is `provider/model` or `provider/model#variant` as
/// documented on [`split_model_reference`]. Catalog availability, advertised
/// variants, and trusted-project scoping are checked separately by the daemon.
pub fn is_valid_model_arg(value: &str) -> bool {
    split_model_reference(value).is_some()
}

/// Parses one of the supported slash commands from message text.
///
/// `/stop` is accepted as an alias for `/cancel` and parses to
/// [`Command::Cancel`]. `/project`, `/resume`, `/model`, `/variant`, and
/// `/unalias` require exactly one validated argument. `/alias` accepts one
/// validated alias and an optional validated session ID target. `/mode` accepts
/// no argument (show current mode) or exactly one lowercase `pult`/`bridge`
/// argument; all other supported commands are no-argument commands.
///
/// The parser is deliberately strict:
///
/// - Leading and trailing whitespace around the command is ignored.
/// - The command name must be lowercase (`/start`, not `/START`).
/// - An optional Telegram bot suffix is accepted on the command token, such
///   as `/start@ghost_link_bot`; the suffix must be non-empty ASCII
///   alphanumeric or underscore characters.
/// - Trailing arguments make no-argument commands invalid; `/project`,
///   `/resume`, `/model`, `/variant`, and `/unalias` accept exactly one
///   syntactically validated token; `/alias` accepts a validated alias and an
///   optional validated session-ID target; `/mode` accepts at most one exact
///   lowercase `pult` or `bridge` token.
/// - Unknown commands, plain text, empty input, and prefixes such as
///   `/startle` return `None`.
///
/// Callers must only invoke this for updates admitted by [`admit_update`];
/// [`AcceptedUpdate::command`] enforces that path.
pub fn parse_command(text: &str) -> Option<Command> {
    match parse_command_input(text) {
        CommandParse::Command(command) => Some(command),
        CommandParse::Invalid(_) | CommandParse::PlainText => None,
    }
}

/// Parses admitted message text into a command, an invalid command, or plain
/// text with argument-aware validation.
///
/// Unlike [`parse_command`], this lets callers reject malformed or unknown
/// slash commands with a safe reply instead of treating them as prompts. No
/// raw argument is included in [`CommandError`].
pub fn parse_command_input(text: &str) -> CommandParse {
    let mut tokens = text.split_whitespace();
    let Some(token) = tokens.next() else {
        return CommandParse::PlainText;
    };
    let Some(command_token) = token.strip_prefix('/') else {
        return CommandParse::PlainText;
    };
    let Some(name) = parse_command_name(command_token) else {
        return CommandParse::Invalid(CommandError::UnknownCommand);
    };

    match name {
        "start" => no_argument_command(&mut tokens, Command::Start, CommandKind::Start),
        "help" => no_argument_command(&mut tokens, Command::Help, CommandKind::Help),
        "new" => no_argument_command(&mut tokens, Command::New, CommandKind::New),
        "projects" => no_argument_command(&mut tokens, Command::Projects, CommandKind::Projects),
        "status" => no_argument_command(&mut tokens, Command::Status, CommandKind::Status),
        "sessions" => no_argument_command(&mut tokens, Command::Sessions, CommandKind::Sessions),
        "models" => no_argument_command(&mut tokens, Command::Models, CommandKind::Models),
        "cancel" | "stop" => no_argument_command(&mut tokens, Command::Cancel, CommandKind::Cancel),
        "project" => argument_command(
            &mut tokens,
            CommandKind::Project,
            Command::Project,
            is_valid_project_name_arg,
        ),
        "resume" => argument_command(
            &mut tokens,
            CommandKind::Resume,
            Command::Resume,
            is_valid_session_id,
        ),
        "alias" => alias_command(&mut tokens),
        "aliases" => no_argument_command(&mut tokens, Command::Aliases, CommandKind::Aliases),
        "unalias" => argument_command(
            &mut tokens,
            CommandKind::Unalias,
            Command::Unalias,
            is_valid_alias,
        ),
        "model" => argument_command(
            &mut tokens,
            CommandKind::Model,
            Command::Model,
            is_valid_model_arg,
        ),
        "variant" => argument_command(
            &mut tokens,
            CommandKind::Variant,
            Command::Variant,
            is_valid_model_variant,
        ),
        "mode" => mode_command(&mut tokens),
        _ => CommandParse::Invalid(CommandError::UnknownCommand),
    }
}

fn alias_command(tokens: &mut std::str::SplitWhitespace<'_>) -> CommandParse {
    let Some(alias) = tokens.next() else {
        return CommandParse::Invalid(CommandError::MissingArgument(CommandKind::Alias));
    };
    if !is_valid_alias(alias) {
        return CommandParse::Invalid(CommandError::InvalidArgument(CommandKind::Alias));
    }
    let target = tokens.next();
    if tokens.next().is_some() {
        return CommandParse::Invalid(CommandError::UnexpectedArguments(CommandKind::Alias));
    }
    let target = match target {
        None => None,
        Some(target) if is_valid_session_id(target) => Some(target.to_owned()),
        Some(_) => return CommandParse::Invalid(CommandError::InvalidArgument(CommandKind::Alias)),
    };
    CommandParse::Command(Command::Alias(alias.to_owned(), target))
}

fn mode_command(tokens: &mut std::str::SplitWhitespace<'_>) -> CommandParse {
    let Some(argument) = tokens.next() else {
        return CommandParse::Command(Command::Mode(None));
    };
    if tokens.next().is_some() {
        return CommandParse::Invalid(CommandError::UnexpectedArguments(CommandKind::Mode));
    }
    match ModeArg::parse(argument) {
        Some(mode) => CommandParse::Command(Command::Mode(Some(mode))),
        None => CommandParse::Invalid(CommandError::InvalidArgument(CommandKind::Mode)),
    }
}

fn parse_command_name(command: &str) -> Option<&str> {
    match command.split_once('@') {
        Some((name, bot_name)) => {
            let valid_bot_name = !bot_name.is_empty()
                && bot_name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            if valid_bot_name { Some(name) } else { None }
        }
        None => Some(command),
    }
}

fn no_argument_command(
    tokens: &mut std::str::SplitWhitespace<'_>,
    command: Command,
    kind: CommandKind,
) -> CommandParse {
    if tokens.next().is_some() {
        CommandParse::Invalid(CommandError::UnexpectedArguments(kind))
    } else {
        CommandParse::Command(command)
    }
}

fn argument_command(
    tokens: &mut std::str::SplitWhitespace<'_>,
    kind: CommandKind,
    build: fn(String) -> Command,
    validate: fn(&str) -> bool,
) -> CommandParse {
    let Some(argument) = tokens.next() else {
        return CommandParse::Invalid(CommandError::MissingArgument(kind));
    };
    if tokens.next().is_some() {
        return CommandParse::Invalid(CommandError::UnexpectedArguments(kind));
    }
    if !validate(argument) {
        return CommandParse::Invalid(CommandError::InvalidArgument(kind));
    }
    CommandParse::Command(build(argument.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALLOWED: &[u64] = &[123_456_789, 987_654_321];
    const ALLOWED_USER: u64 = 123_456_789;
    const OTHER_ALLOWED_USER: u64 = 987_654_321;
    const STRANGER: u64 = 555_555_555;
    const PRIVATE_CHAT: i64 = 123_456_789;
    const MESSAGE_TEXT: &str = "private message body /start";

    fn message(from_id: Option<u64>, chat_kind: ChatKind, text: Option<&str>) -> MessageUpdate {
        MessageUpdate {
            update_id: 42,
            message_id: None,
            media_group_id: None,
            from_id,
            chat_id: PRIVATE_CHAT,
            chat_kind,
            text: text.map(str::to_owned),
            message_date: 1_767_000_000,
            attachment: None,
        }
    }

    fn expect_accepted(admission: Admission) -> AcceptedUpdate {
        match admission {
            Admission::Accepted(update) => update,
            Admission::Rejected(reason) => {
                panic!("expected accepted update, got rejection: {reason}")
            }
        }
    }

    fn expect_rejected(admission: Admission, expected: RejectReason) {
        assert_eq!(admission, Admission::Rejected(expected));
    }

    #[test]
    fn allowlisted_user_in_private_chat_is_accepted() {
        let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(MESSAGE_TEXT));

        let accepted = expect_accepted(admit_update(&update, ALLOWED));

        assert_eq!(accepted.update_id(), 42);
        assert_eq!(accepted.from_id(), ALLOWED_USER);
        assert_eq!(accepted.chat_id(), PRIVATE_CHAT);
        assert_eq!(accepted.text(), Some(MESSAGE_TEXT));
        assert_eq!(accepted.message_date(), 1_767_000_000);
    }

    #[test]
    fn every_allowlisted_user_is_accepted() {
        let update = message(Some(OTHER_ALLOWED_USER), ChatKind::Private, None);

        let accepted = expect_accepted(admit_update(&update, ALLOWED));

        assert_eq!(accepted.from_id(), OTHER_ALLOWED_USER);
        assert_eq!(accepted.text(), None);
    }

    #[test]
    fn missing_sender_is_rejected() {
        let update = message(None, ChatKind::Private, Some("/start"));

        expect_rejected(admit_update(&update, ALLOWED), RejectReason::MissingSender);
    }

    #[test]
    fn non_allowlisted_sender_is_rejected() {
        let update = message(Some(STRANGER), ChatKind::Private, Some("/start"));

        expect_rejected(admit_update(&update, ALLOWED), RejectReason::NotAllowlisted);
    }

    #[test]
    fn empty_allowlist_rejects_everyone() {
        let update = message(Some(ALLOWED_USER), ChatKind::Private, Some("/start"));

        expect_rejected(admit_update(&update, &[]), RejectReason::NotAllowlisted);
    }

    #[test]
    fn non_private_chats_are_rejected_for_allowlisted_users() {
        for chat_kind in [
            ChatKind::Group,
            ChatKind::Supergroup,
            ChatKind::Channel,
            ChatKind::Unknown,
        ] {
            let update = message(Some(ALLOWED_USER), chat_kind, Some("/start"));

            expect_rejected(admit_update(&update, ALLOWED), RejectReason::NotPrivateChat);
        }
    }

    #[test]
    fn allowlist_is_checked_before_chat_kind() {
        let unknown_in_group = message(Some(STRANGER), ChatKind::Group, Some("/start"));
        expect_rejected(
            admit_update(&unknown_in_group, ALLOWED),
            RejectReason::NotAllowlisted,
        );

        let allowed_in_group = message(Some(ALLOWED_USER), ChatKind::Group, Some("/start"));
        expect_rejected(
            admit_update(&allowed_in_group, ALLOWED),
            RejectReason::NotPrivateChat,
        );
    }

    #[test]
    fn rejected_updates_never_produce_a_command_or_keep_text() {
        let stranger_command = message(Some(STRANGER), ChatKind::Private, Some("/start"));
        let Admission::Rejected(reason) = admit_update(&stranger_command, ALLOWED) else {
            panic!("stranger command must be rejected");
        };
        assert_eq!(reason, RejectReason::NotAllowlisted);
        assert_eq!(format!("{reason}"), "sender is not allowlisted");
        assert!(!format!("{reason:?}").contains("/start"));
        assert!(!format!("{reason}").contains("/start"));

        let group_command = message(Some(ALLOWED_USER), ChatKind::Group, Some("/helpx"));
        let Admission::Rejected(reason) = admit_update(&group_command, ALLOWED) else {
            panic!("group command must be rejected");
        };
        assert_eq!(reason, RejectReason::NotPrivateChat);
        assert!(!format!("{reason:?}").contains("/helpx"));
    }

    #[test]
    fn debug_outputs_redact_message_text() {
        let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(MESSAGE_TEXT));
        let update_debug = format!("{update:?}");
        assert!(update_debug.contains("[REDACTED]"));
        assert!(!update_debug.contains(MESSAGE_TEXT));

        let admission = admit_update(&update, ALLOWED);
        let admission_debug = format!("{admission:?}");
        assert!(admission_debug.contains("[REDACTED]"));
        assert!(!admission_debug.contains(MESSAGE_TEXT));
    }

    #[test]
    fn admitted_private_user_can_parse_each_command() {
        for (text, expected) in [
            ("/start", Command::Start),
            ("/help", Command::Help),
            ("/new", Command::New),
            ("/status", Command::Status),
            ("/cancel", Command::Cancel),
            ("/projects", Command::Projects),
            ("/sessions", Command::Sessions),
            ("/aliases", Command::Aliases),
            ("/models", Command::Models),
        ] {
            let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(text));
            let accepted = expect_accepted(admit_update(&update, ALLOWED));

            assert_eq!(expected.as_str(), text);
            assert_eq!(accepted.command(), Some(expected.clone()));
            assert_eq!(parse_command(text), Some(expected));
        }
        assert_eq!(parse_command("/stop"), Some(Command::Cancel));
        assert_eq!(Command::Cancel.as_str(), "/cancel");
    }

    #[test]
    fn parse_mode_command_accepts_show_set_bot_suffix_and_whitespace() {
        for (text, expected) in [
            ("/mode", Command::Mode(None)),
            ("  /mode  ", Command::Mode(None)),
            ("/mode@ghost_link_bot", Command::Mode(None)),
            ("/mode pult", Command::Mode(Some(ModeArg::Pult))),
            ("/mode bridge", Command::Mode(Some(ModeArg::Bridge))),
            (
                "  /mode@ghost_link_bot  bridge \n",
                Command::Mode(Some(ModeArg::Bridge)),
            ),
        ] {
            assert_eq!(parse_command(text), Some(expected.clone()), "{text:?}");
            assert_eq!(
                parse_command_input(text),
                CommandParse::Command(expected.clone()),
                "{text:?}"
            );
            let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(text));
            let accepted = expect_accepted(admit_update(&update, ALLOWED));
            assert_eq!(accepted.command(), Some(expected.clone()));
            let command = accepted.command().expect("command");
            assert_eq!(command.as_str(), "/mode");
            assert_eq!(command.kind(), CommandKind::Mode);
            assert_eq!(CommandKind::Mode.as_str(), "/mode");
        }
        assert_eq!(
            Command::Mode(None).argument(),
            None,
            "show-mode form has no argument"
        );
        assert_eq!(Command::Mode(Some(ModeArg::Pult)).argument(), Some("pult"));
        assert_eq!(
            Command::Mode(Some(ModeArg::Bridge)).argument(),
            Some("bridge")
        );
        assert_eq!(format!("{:?}", Command::Mode(None)), "/mode");
        assert_eq!(
            format!("{:?}", Command::Mode(Some(ModeArg::Bridge))),
            "/mode(bridge)"
        );
        assert_eq!(ModeArg::Pult.as_str(), "pult");
        assert_eq!(ModeArg::Bridge.as_str(), "bridge");
        assert_eq!(ModeArg::parse("pult"), Some(ModeArg::Pult));
        assert_eq!(ModeArg::parse("bridge"), Some(ModeArg::Bridge));
    }

    #[test]
    fn parse_mode_command_rejects_invalid_case_extra_tokens_and_slash_forms() {
        for (text, expected_error) in [
            (
                "/mode PULT",
                CommandError::InvalidArgument(CommandKind::Mode),
            ),
            (
                "/mode Bridge",
                CommandError::InvalidArgument(CommandKind::Mode),
            ),
            (
                "/mode telegram",
                CommandError::InvalidArgument(CommandKind::Mode),
            ),
            (
                "/mode /bridge",
                CommandError::InvalidArgument(CommandKind::Mode),
            ),
            (
                "/mode pult extra",
                CommandError::UnexpectedArguments(CommandKind::Mode),
            ),
            (
                "/mode bridge now",
                CommandError::UnexpectedArguments(CommandKind::Mode),
            ),
            (
                "/mode@ghost_link_bot pult extra",
                CommandError::UnexpectedArguments(CommandKind::Mode),
            ),
            ("/mode@bad-name bridge", CommandError::UnknownCommand),
            ("/mode@", CommandError::UnknownCommand),
            ("/MODE bridge", CommandError::UnknownCommand),
            ("/mode/", CommandError::UnknownCommand),
            ("/mode?bridge", CommandError::UnknownCommand),
            ("//mode bridge", CommandError::UnknownCommand),
        ] {
            assert_eq!(parse_command(text), None, "{text:?}");
            let parsed = parse_command_input(text);
            assert_eq!(parsed, CommandParse::Invalid(expected_error), "{text:?}");
        }
    }

    #[test]
    fn parse_alias_commands_accept_strict_forms_bot_suffix_and_whitespace() {
        let max_alias = "a".repeat(MAX_ALIAS_CHARS);
        let max_alias_cmd = format!("/alias {max_alias}");
        let max_unalias_cmd = format!("/unalias {max_alias}");
        for (text, expected) in [
            ("/alias work", Command::Alias("work".to_owned(), None)),
            (
                "  /alias@ghost_link_bot  my-project_2 \n",
                Command::Alias("my-project_2".to_owned(), None),
            ),
            ("/alias a", Command::Alias("a".to_owned(), None)),
            ("/alias 0", Command::Alias("0".to_owned(), None)),
            (
                max_alias_cmd.as_str(),
                Command::Alias(max_alias.clone(), None),
            ),
            (
                "/alias work ses_abc-123",
                Command::Alias("work".to_owned(), Some("ses_abc-123".to_owned())),
            ),
            (
                "  /alias@ghost_link_bot  work  ses_ABC_123 \n",
                Command::Alias("work".to_owned(), Some("ses_ABC_123".to_owned())),
            ),
        ] {
            assert_eq!(parse_command(text), Some(expected.clone()), "{text:?}");
            assert_eq!(
                parse_command_input(text),
                CommandParse::Command(expected.clone()),
                "{text:?}"
            );
            let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(text));
            let accepted = expect_accepted(admit_update(&update, ALLOWED));
            assert_eq!(accepted.command(), Some(expected.clone()));
            let command = accepted.command().expect("command");
            assert_eq!(command.as_str(), "/alias");
            assert_eq!(command.kind(), CommandKind::Alias);
            assert_eq!(CommandKind::Alias.as_str(), "/alias");
            let alias = match &expected {
                Command::Alias(alias, _) => alias.clone(),
                _ => unreachable!(),
            };
            assert_eq!(command.argument(), Some(alias.as_str()));
            let debug = format!("{command:?}");
            assert_eq!(debug, "/alias([REDACTED])");
            if alias.len() > 1 {
                assert!(!debug.contains(&alias), "{debug}");
            }
            if let Command::Alias(_, Some(target)) = &expected {
                assert!(!debug.contains(target), "{debug}");
            }
        }

        for (text, expected) in [
            ("/aliases", Command::Aliases),
            ("  /aliases@ghost_link_bot  ", Command::Aliases),
        ] {
            assert_eq!(parse_command(text), Some(expected.clone()), "{text:?}");
            let command = parse_command_input(text);
            assert_eq!(command, CommandParse::Command(expected.clone()), "{text:?}");
            assert_eq!(Command::Aliases.as_str(), "/aliases");
            assert_eq!(Command::Aliases.kind(), CommandKind::Aliases);
            assert_eq!(CommandKind::Aliases.as_str(), "/aliases");
            assert_eq!(Command::Aliases.argument(), None);
            assert_eq!(format!("{:?}", Command::Aliases), "/aliases");
        }

        for (text, expected) in [
            ("/unalias work", Command::Unalias("work".to_owned())),
            (
                "  /unalias@ghost_link_bot  my-project_2 \n",
                Command::Unalias("my-project_2".to_owned()),
            ),
            ("/unalias a", Command::Unalias("a".to_owned())),
            (
                max_unalias_cmd.as_str(),
                Command::Unalias(max_alias.clone()),
            ),
        ] {
            assert_eq!(parse_command(text), Some(expected.clone()), "{text:?}");
            assert_eq!(
                parse_command_input(text),
                CommandParse::Command(expected.clone()),
                "{text:?}"
            );
            let command = parse_command(text).expect("command");
            assert_eq!(command.as_str(), "/unalias");
            assert_eq!(command.kind(), CommandKind::Unalias);
            assert_eq!(CommandKind::Unalias.as_str(), "/unalias");
            let alias = match &expected {
                Command::Unalias(alias) => alias.clone(),
                _ => unreachable!(),
            };
            assert_eq!(command.argument(), Some(alias.as_str()));
            let debug = format!("{command:?}");
            assert_eq!(debug, "/unalias([REDACTED])");
            if alias.len() > 1 {
                assert!(!debug.contains(&alias), "{debug}");
            }
        }

        // `/resume` keeps accepting alias-shaped arguments directly.
        assert_eq!(
            parse_command("/resume work"),
            Some(Command::Resume("work".to_owned()))
        );
        assert_eq!(
            parse_command("/resume ses_ABC_123"),
            Some(Command::Resume("ses_ABC_123".to_owned()))
        );
    }

    #[test]
    fn parse_alias_commands_reject_invalid_missing_extra_and_malformed_forms_without_echo() {
        let too_long = "a".repeat(MAX_ALIAS_CHARS + 1);
        let cases: Vec<(String, CommandError)> = vec![
            (
                "/alias".to_owned(),
                CommandError::MissingArgument(CommandKind::Alias),
            ),
            (
                "/alias@ghost_link_bot".to_owned(),
                CommandError::MissingArgument(CommandKind::Alias),
            ),
            (
                "/alias Work".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias _work".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias -work".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias work!".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias work/path".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias work.dot".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                format!("/alias {too_long}"),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias work ../etc".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias work ses.bad".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias work ses/bad".to_owned(),
                CommandError::InvalidArgument(CommandKind::Alias),
            ),
            (
                "/alias work a b".to_owned(),
                CommandError::UnexpectedArguments(CommandKind::Alias),
            ),
            (
                "/alias work ses_ok extra".to_owned(),
                CommandError::UnexpectedArguments(CommandKind::Alias),
            ),
            (
                "/aliases extra".to_owned(),
                CommandError::UnexpectedArguments(CommandKind::Aliases),
            ),
            (
                "/unalias".to_owned(),
                CommandError::MissingArgument(CommandKind::Unalias),
            ),
            (
                "/unalias@ghost_link_bot".to_owned(),
                CommandError::MissingArgument(CommandKind::Unalias),
            ),
            (
                "/unalias Work".to_owned(),
                CommandError::InvalidArgument(CommandKind::Unalias),
            ),
            (
                "/unalias _work".to_owned(),
                CommandError::InvalidArgument(CommandKind::Unalias),
            ),
            (
                "/unalias work extra".to_owned(),
                CommandError::UnexpectedArguments(CommandKind::Unalias),
            ),
            (
                format!("/unalias {too_long}"),
                CommandError::InvalidArgument(CommandKind::Unalias),
            ),
            ("/alias/".to_owned(), CommandError::UnknownCommand),
            ("//alias work".to_owned(), CommandError::UnknownCommand),
            ("/ALIAS work".to_owned(), CommandError::UnknownCommand),
            ("/Aliases".to_owned(), CommandError::UnknownCommand),
            ("/Unalias work".to_owned(), CommandError::UnknownCommand),
            (
                "/alias@bad-name work".to_owned(),
                CommandError::UnknownCommand,
            ),
            ("/aliases@".to_owned(), CommandError::UnknownCommand),
        ];
        for (text, expected_error) in cases {
            assert_eq!(parse_command(&text), None, "{text:?}");
            let parsed = parse_command_input(&text);
            assert_eq!(parsed, CommandParse::Invalid(expected_error), "{text:?}");
            let rendered = format!("{parsed:?}");
            for raw in [
                "Work", "_work", "-work", "work!", "../etc", "ses.bad", "too_long",
            ] {
                assert!(!rendered.contains(raw), "leaked {raw} in {rendered}");
            }
            assert!(!rendered.contains(&too_long), "{rendered}");
        }
        assert_eq!(parse_command_input("alias work"), CommandParse::PlainText);
    }

    #[test]
    fn alias_validator_enforces_exact_bounded_syntax() {
        let max_alias = "a".repeat(MAX_ALIAS_CHARS);
        for valid in [
            "a",
            "0",
            "work",
            "my-project_2",
            "a_b-c9",
            max_alias.as_str(),
        ] {
            assert!(is_valid_alias(valid), "{valid:?}");
        }
        let too_long = "a".repeat(MAX_ALIAS_CHARS + 1);
        for invalid in [
            "",
            " ",
            "Work",
            "WORK",
            "_work",
            "-work",
            "work!",
            "work.dot",
            "work/path",
            "work path",
            "work\\path",
            "контакт",
            too_long.as_str(),
        ] {
            assert!(!is_valid_alias(invalid), "{invalid:?}");
        }
        // Every valid alias is also a valid session-ID token for `/resume`.
        assert!(is_valid_alias(max_alias.as_str()));
        assert!(is_valid_session_id(&max_alias));
    }

    #[test]
    fn parse_command_accepts_validated_arguments_bot_suffix_and_whitespace() {
        for (text, expected) in [
            (
                "/project ghostlink",
                Command::Project("ghostlink".to_owned()),
            ),
            (
                "  /project@ghost_link_bot  my-project_2 \n",
                Command::Project("my-project_2".to_owned()),
            ),
            ("/project repo.v2", Command::Project("repo.v2".to_owned())),
            ("/resume ses_abc", Command::Resume("ses_abc".to_owned())),
            (
                "\t/resume@my_bot ses-ABC_123\n",
                Command::Resume("ses-ABC_123".to_owned()),
            ),
            (
                "/model openai/gpt-5",
                Command::Model("openai/gpt-5".to_owned()),
            ),
            (
                "  /model@ghost_link_bot  anthropic/claude-sonnet-4.5 \n",
                Command::Model("anthropic/claude-sonnet-4.5".to_owned()),
            ),
            (
                "/model openrouter/anthropic/claude-3.5",
                Command::Model("openrouter/anthropic/claude-3.5".to_owned()),
            ),
            (
                "/model ollama/llama3:8b",
                Command::Model("ollama/llama3:8b".to_owned()),
            ),
            (
                "/model google/gemini@2025-01",
                Command::Model("google/gemini@2025-01".to_owned()),
            ),
            (
                "/model openai/gpt-5#high",
                Command::Model("openai/gpt-5#high".to_owned()),
            ),
            (
                "/model openai/gpt-5#default",
                Command::Model("openai/gpt-5#default".to_owned()),
            ),
            (
                "  /model@ghost_link_bot anthropic/claude-sonnet-4.5#max \n",
                Command::Model("anthropic/claude-sonnet-4.5#max".to_owned()),
            ),
            ("/variant low", Command::Variant("low".to_owned())),
            ("/variant high", Command::Variant("high".to_owned())),
            ("/variant max", Command::Variant("max".to_owned())),
            ("/variant default", Command::Variant("default".to_owned())),
            (
                "  /variant@ghost_link_bot  high_2.0 \n",
                Command::Variant("high_2.0".to_owned()),
            ),
        ] {
            assert_eq!(parse_command(text), Some(expected.clone()), "{text:?}");
            assert_eq!(
                parse_command_input(text),
                CommandParse::Command(expected.clone()),
                "{text:?}"
            );
            let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(text));
            let accepted = expect_accepted(admit_update(&update, ALLOWED));
            assert_eq!(accepted.command(), Some(expected.clone()));
            assert_eq!(
                accepted.command_parse(),
                CommandParse::Command(expected.clone())
            );
            let command = accepted.command().expect("command");
            assert_eq!(command.kind(), expected.kind());
            assert_eq!(command.argument(), expected.argument());
            assert!(!format!("{command:?}").contains(expected.argument().unwrap()));
        }
        assert_eq!(
            Command::Project("ghostlink".to_owned()).as_str(),
            "/project"
        );
        assert_eq!(Command::Resume("ses_abc".to_owned()).as_str(), "/resume");
        assert_eq!(
            Command::Resume("ses_abc".to_owned()).argument(),
            Some("ses_abc")
        );
        assert_eq!(Command::Model("openai/gpt-5".to_owned()).as_str(), "/model");
        assert_eq!(
            Command::Model("openai/gpt-5".to_owned()).argument(),
            Some("openai/gpt-5")
        );
        assert_eq!(
            Command::Model("openai/gpt-5#high".to_owned()).as_str(),
            "/model"
        );
        assert_eq!(
            Command::Model("openai/gpt-5#high".to_owned()).kind(),
            CommandKind::Model
        );
        assert_eq!(
            Command::Model("openai/gpt-5#high".to_owned()).argument(),
            Some("openai/gpt-5#high")
        );
        assert_eq!(Command::Variant("high".to_owned()).as_str(), "/variant");
        assert_eq!(
            Command::Variant("high".to_owned()).kind(),
            CommandKind::Variant
        );
        assert_eq!(CommandKind::Variant.as_str(), "/variant");
        assert_eq!(Command::Variant("high".to_owned()).argument(), Some("high"));
        let variant_debug = format!("{:?}", Command::Variant("secret-high".to_owned()));
        assert_eq!(variant_debug, "/variant([REDACTED])");
        assert!(!variant_debug.contains("secret-high"));
        assert_eq!(Command::Models.as_str(), "/models");
        assert_eq!(Command::Models.kind(), CommandKind::Models);
        assert_eq!(Command::Models.argument(), None);
        assert_eq!(Command::Start.argument(), None);
    }

    #[test]
    fn parse_command_rejects_missing_extra_and_invalid_arguments_without_echoing_them() {
        for (text, expected_error) in [
            (
                "/project",
                CommandError::MissingArgument(CommandKind::Project),
            ),
            (
                "/project@ghost_link_bot",
                CommandError::MissingArgument(CommandKind::Project),
            ),
            (
                "/project one two",
                CommandError::UnexpectedArguments(CommandKind::Project),
            ),
            (
                "/resume",
                CommandError::MissingArgument(CommandKind::Resume),
            ),
            (
                "/resume ses_a ses_b",
                CommandError::UnexpectedArguments(CommandKind::Resume),
            ),
            (
                "/project ../../etc",
                CommandError::InvalidArgument(CommandKind::Project),
            ),
            (
                "/project /etc",
                CommandError::InvalidArgument(CommandKind::Project),
            ),
            (
                "/project ..",
                CommandError::InvalidArgument(CommandKind::Project),
            ),
            (
                "/project .",
                CommandError::InvalidArgument(CommandKind::Project),
            ),
            (
                "/project ../secret",
                CommandError::InvalidArgument(CommandKind::Project),
            ),
            (
                "/project C:\\Windows",
                CommandError::InvalidArgument(CommandKind::Project),
            ),
            (
                "/project a/b",
                CommandError::InvalidArgument(CommandKind::Project),
            ),
            (
                "/resume ../../etc",
                CommandError::InvalidArgument(CommandKind::Resume),
            ),
            (
                "/resume ses/bad",
                CommandError::InvalidArgument(CommandKind::Resume),
            ),
            (
                "/resume ses.bad",
                CommandError::InvalidArgument(CommandKind::Resume),
            ),
            (
                "/resume bad id",
                CommandError::UnexpectedArguments(CommandKind::Resume),
            ),
            (
                "/resume ses_ok@bot",
                CommandError::InvalidArgument(CommandKind::Resume),
            ),
            ("/model", CommandError::MissingArgument(CommandKind::Model)),
            (
                "/model@ghost_link_bot",
                CommandError::MissingArgument(CommandKind::Model),
            ),
            (
                "/model openai/gpt-5 extra",
                CommandError::UnexpectedArguments(CommandKind::Model),
            ),
            (
                "/model provider",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model /model",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model /provider/model",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/../secret",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model ../etc/passwd",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model http://example.com/model",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/model?x=1",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/model#",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/model#high#low",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/#model",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider#x/model",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/model#high!",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/model provider/model\\path",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/variant",
                CommandError::MissingArgument(CommandKind::Variant),
            ),
            (
                "/variant@ghost_link_bot",
                CommandError::MissingArgument(CommandKind::Variant),
            ),
            (
                "/variant low high",
                CommandError::UnexpectedArguments(CommandKind::Variant),
            ),
            (
                "/variant high/bad",
                CommandError::InvalidArgument(CommandKind::Variant),
            ),
            (
                "/variant ../etc",
                CommandError::InvalidArgument(CommandKind::Variant),
            ),
            (
                "/variant high!",
                CommandError::InvalidArgument(CommandKind::Variant),
            ),
            (
                "/variant high#low",
                CommandError::InvalidArgument(CommandKind::Variant),
            ),
            (
                "/variant high\u{0007}",
                CommandError::InvalidArgument(CommandKind::Variant),
            ),
            (
                "/model provider//model",
                CommandError::InvalidArgument(CommandKind::Model),
            ),
            (
                "/models extra",
                CommandError::UnexpectedArguments(CommandKind::Models),
            ),
            (
                "/projects extra",
                CommandError::UnexpectedArguments(CommandKind::Projects),
            ),
            (
                "/sessions all",
                CommandError::UnexpectedArguments(CommandKind::Sessions),
            ),
            ("/project@bad-name ghostlink", CommandError::UnknownCommand),
            ("/unknown", CommandError::UnknownCommand),
            ("/START", CommandError::UnknownCommand),
        ] {
            assert_eq!(parse_command(text), None, "{text:?}");
            let parsed = parse_command_input(text);
            assert_eq!(parsed, CommandParse::Invalid(expected_error), "{text:?}");
            let rendered = format!("{parsed:?}");
            assert!(!rendered.contains("../../etc"), "{rendered}");
            assert!(!rendered.contains("/etc"), "{rendered}");
        }
        let long_variant = format!("/variant {}", "v".repeat(MAX_MODEL_VARIANT_CHARS + 1));
        assert_eq!(
            parse_command_input(&long_variant),
            CommandParse::Invalid(CommandError::InvalidArgument(CommandKind::Variant))
        );
        let long_variant_debug = format!("{:?}", parse_command_input(&long_variant));
        assert!(!long_variant_debug.contains(&"v".repeat(MAX_MODEL_VARIANT_CHARS)));
        assert_eq!(parse_command_input("plain text"), CommandParse::PlainText);
        assert_eq!(parse_command_input("   "), CommandParse::PlainText);
        assert_eq!(
            Command::Project("../../etc".to_owned()).argument(),
            Some("../../etc")
        );
    }

    #[test]
    fn argument_validators_enforce_safe_bounded_syntax() {
        assert!(is_valid_session_id("ses_abc-123"));
        assert!(is_valid_session_id(&"a".repeat(MAX_SESSION_ID_CHARS)));
        for invalid in [
            "",
            " ",
            "ses.bad",
            "ses/bad",
            "..",
            "ses bad",
            "ses@bad",
            "ses\n",
            &"a".repeat(MAX_SESSION_ID_CHARS + 1),
        ] {
            assert!(!is_valid_session_id(invalid), "{invalid:?}");
        }
        assert!(is_valid_project_name_arg("ghostlink"));
        assert!(is_valid_project_name_arg("my.repo-2_test"));
        assert!(is_valid_project_name_arg(
            &"a".repeat(MAX_PROJECT_ARG_CHARS)
        ));
        for invalid in [
            "",
            ".",
            "..",
            "../etc",
            "/etc",
            "a/b",
            "a\\b",
            ".hidden",
            "a b",
            "a\tb",
            "a\nb",
            &"a".repeat(MAX_PROJECT_ARG_CHARS + 1),
        ] {
            assert!(!is_valid_project_name_arg(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn model_argument_validation_and_splitting_are_safe_and_bounded() {
        for (value, expected) in [
            ("openai/gpt-5", ("openai", "gpt-5")),
            (
                "anthropic/claude-sonnet-4.5",
                ("anthropic", "claude-sonnet-4.5"),
            ),
            (
                "openrouter/anthropic/claude-3.5",
                ("openrouter", "anthropic/claude-3.5"),
            ),
            ("ollama/llama3:8b", ("ollama", "llama3:8b")),
            ("google/gemini@2025-01", ("google", "gemini@2025-01")),
            ("my-provider_2/model-v1", ("my-provider_2", "model-v1")),
        ] {
            assert!(is_valid_model_arg(value), "{value:?}");
            assert_eq!(split_model_arg(value), Some(expected), "{value:?}");
            assert_eq!(
                split_model_reference(value),
                Some((expected.0, expected.1, None)),
                "{value:?}"
            );
        }
        for (value, expected) in [
            ("openai/gpt-5#high", ("openai", "gpt-5", Some("high"))),
            ("openai/gpt-5#default", ("openai", "gpt-5", Some("default"))),
            (
                "openrouter/anthropic/claude-3.5#max",
                ("openrouter", "anthropic/claude-3.5", Some("max")),
            ),
            (
                "my-provider_2/model-v1#x_2.0",
                ("my-provider_2", "model-v1", Some("x_2.0")),
            ),
        ] {
            assert!(is_valid_model_arg(value), "{value:?}");
            assert_eq!(split_model_reference(value), Some(expected), "{value:?}");
            assert_eq!(split_model_arg(value), None, "{value:?}");
        }
        let max_provider = format!("{}/m", "p".repeat(MAX_MODEL_PROVIDER_CHARS));
        assert!(is_valid_model_arg(&max_provider));
        let max_model = format!("p/{}", "m".repeat(MAX_MODEL_ARG_CHARS - 2));
        assert!(is_valid_model_arg(&max_model));
        let max_variant = "v".repeat(MAX_MODEL_VARIANT_CHARS);
        assert!(is_valid_model_variant(&max_variant));
        let with_variant = format!("p/m#{max_variant}");
        assert!(is_valid_model_arg(&with_variant));
        assert_eq!(
            split_model_reference(&with_variant),
            Some(("p", "m", Some(max_variant.as_str())))
        );
        let max_model_id = "m".repeat(MAX_MODEL_ID_CHARS);
        assert!(is_valid_model_id(&max_model_id));
        assert!(!is_valid_model_id(&format!("{max_model_id}m")));
        let over_arg = format!("{}/{}", "p".repeat(200), "m".repeat(57));
        assert!(over_arg.len() > MAX_MODEL_ARG_CHARS);
        assert!(!is_valid_model_arg(&over_arg));
        let over_arg_with_variant = format!("{max_model}#high");
        assert!(over_arg_with_variant.len() > MAX_MODEL_ARG_CHARS);
        assert!(!is_valid_model_arg(&over_arg_with_variant));
        let over_model = format!("p/{}", "m".repeat(MAX_MODEL_ID_CHARS + 1));
        assert!(!is_valid_model_arg(&over_model));

        for invalid in [
            "",
            "provider",
            "/model",
            "provider/",
            "provider//model",
            "provider/../model",
            "../etc/passwd",
            "http://example.com/model",
            "provider/model?query=1",
            "provider/model#",
            "provider/model##",
            "provider/model#high#low",
            "provider/#model",
            "provider#x/model",
            "provider/model#high!",
            "provider/model#../etc",
            "provider/model#high low",
            "provider/model#high\n",
            "provider/model path",
            "provider/model\n",
            "provider\\model",
            "provider%2fmodel",
            "provider|model",
            ".provider/model",
            "provider/.model",
            "provider/model/",
            "provider/model\\name",
            &format!("provider/model#{}", "v".repeat(MAX_MODEL_VARIANT_CHARS + 1)),
            &"p".repeat(MAX_MODEL_PROVIDER_CHARS + 1),
            &format!("p/{}", "m".repeat(MAX_MODEL_ID_CHARS + 1)),
        ] {
            assert!(!is_valid_model_arg(invalid), "{invalid:?}");
            assert_eq!(split_model_reference(invalid), None, "{invalid:?}");
            assert_eq!(split_model_arg(invalid), None, "{invalid:?}");
        }
        assert_eq!(
            split_model_reference("provider/model#fragment"),
            Some(("provider", "model", Some("fragment")))
        );
        assert!(is_valid_model_arg("provider/model#fragment"));
        let over_variant = "v".repeat(MAX_MODEL_VARIANT_CHARS + 1);
        for (variant, expected) in [
            ("low", true),
            ("medium", true),
            ("high", true),
            ("max", true),
            ("default", true),
            ("high-2_1.0", true),
            ("", false),
            ("high low", false),
            ("high\n", false),
            ("../etc", false),
            ("high/bad", false),
            ("high#low", false),
            (max_variant.as_str(), true),
            (over_variant.as_str(), false),
        ] {
            assert_eq!(
                is_valid_model_variant(variant),
                expected,
                "variant={variant:?}"
            );
        }
        assert!(!is_valid_model_arg(&format!(
            "provider/model#{over_variant}"
        )));
        assert!(is_valid_model_provider_id("open-ai_2.0"));
        assert!(!is_valid_model_provider_id("open/ai"));
        assert!(!is_valid_model_provider_id(".."));
        assert!(!is_valid_model_provider_id("open ai"));
        assert!(!is_valid_model_id("model space"));
        assert!(!is_valid_model_id("model?x"));
        assert!(!is_valid_model_id("model\\x"));
        assert!(!is_valid_model_id(".."));
    }

    #[test]
    fn parse_command_accepts_bot_suffix_and_surrounding_whitespace() {
        assert_eq!(
            parse_command("  /start@ghost_link_bot  "),
            Some(Command::Start)
        );
        assert_eq!(parse_command("\n/help@my_bot\t"), Some(Command::Help));
        assert_eq!(parse_command("/new@bot_123"), Some(Command::New));
        assert_eq!(parse_command("/status@A_B"), Some(Command::Status));
        assert_eq!(
            parse_command(" /cancel@ghost_link_bot\n"),
            Some(Command::Cancel)
        );
        assert_eq!(parse_command("/stop@ghost_link_bot"), Some(Command::Cancel));
        assert_eq!(
            parse_command(" /variant@ghost_link_bot high "),
            Some(Command::Variant("high".to_owned()))
        );
        assert_eq!(
            parse_command("/model@ghost_link_bot mockmock/mock-model#max"),
            Some(Command::Model("mockmock/mock-model#max".to_owned()))
        );
    }

    #[test]
    fn parse_command_rejects_extra_arguments_and_uppercase_commands() {
        for text in [
            "/start payload",
            "/help me",
            "/new now",
            "/status all",
            "/cancel now",
            "/stop now",
            "/start@ghost_link_bot extra",
            "/cancel@ghost_link_bot extra",
            "/START",
            "/Help",
            "/Cancel",
            "/STOP",
            "/start@",
            "/start@@bot",
            "/start@bad-name",
            "/start@bad.name",
            "/start@bot/extra",
            "/variant",
            "/variant low high",
            "/variant high/extra",
            "/VARIANT high",
            "/variant@bad-name high",
        ] {
            assert_eq!(parse_command(text), None, "expected None for {text:?}");
        }
    }

    #[test]
    fn parse_command_rejects_unknown_commands_and_plain_text() {
        for text in [
            "",
            "   ",
            "hello",
            "start",
            "/unknown",
            "//start",
            "/ start",
            "/startle",
            "/helpme",
            "/cancelnow",
            "/stopper",
        ] {
            assert_eq!(parse_command(text), None, "expected None for {text:?}");
        }
    }

    #[test]
    fn parse_command_rejects_empty_input_on_admitted_message() {
        let update = message(Some(ALLOWED_USER), ChatKind::Private, None);
        let accepted = expect_accepted(admit_update(&update, ALLOWED));

        assert_eq!(accepted.command(), None);
    }

    const KEY_32: &str = "0123456789abcdef0123456789abcdef";
    const KEY_16: &str = "0123456789abcdef";

    fn callback(
        from_id: Option<u64>,
        chat_id: Option<i64>,
        chat_kind: Option<ChatKind>,
        data: Option<&str>,
    ) -> CallbackQueryUpdate {
        CallbackQueryUpdate {
            update_id: 77,
            callback_query_id: "callback-77".to_owned(),
            from_id,
            chat_id,
            message_id: Some(55),
            chat_kind,
            data: data.map(str::to_owned),
        }
    }

    fn expect_callback_accepted(admission: CallbackAdmission) -> AcceptedCallback {
        match admission {
            CallbackAdmission::Accepted(accepted) => accepted,
            CallbackAdmission::Rejected(reason) => {
                panic!("expected accepted callback, got rejection: {reason}")
            }
        }
    }

    fn expect_callback_rejected(admission: CallbackAdmission, expected: CallbackRejectReason) {
        assert_eq!(admission, CallbackAdmission::Rejected(expected));
    }

    #[test]
    fn callback_action_data_round_trips_and_respects_64_byte_limit() {
        for (action, prefix) in [
            (CallbackAction::Queue, "q"),
            (CallbackAction::InterruptAndSend, "x"),
            (CallbackAction::PermissionOnce, "po"),
            (CallbackAction::PermissionAlways, "pa"),
            (CallbackAction::PermissionDeny, "pd"),
            (CallbackAction::PermissionAlwaysConfirm, "ya"),
            (CallbackAction::PermissionAlwaysDeny, "yn"),
            (CallbackAction::FormCancel, "fc"),
            (CallbackAction::StaleMessageConfirm, "sa"),
            (CallbackAction::StaleMessageDiscard, "sd"),
        ] {
            for key in [KEY_16, KEY_32] {
                let data = action.callback_data(key).expect("valid callback data");
                assert_eq!(data, format!("{prefix}:{key}"));
                assert!(data.len() <= CALLBACK_DATA_MAX_BYTES);
                assert_eq!(
                    CallbackAction::parse_callback_data(&data),
                    Some((action, key.to_owned(), None))
                );
            }
            assert_eq!(
                action.callback_data(KEY_32).expect("max key fits").len(),
                prefix.len() + 1 + KEY_32.len()
            );
        }
        assert!(CallbackAction::FormOption.callback_data(KEY_32).is_err());
        for option_index in [0, 1, 42, 9_999] {
            for key in [KEY_16, KEY_32] {
                let data = CallbackAction::form_option_callback_data(key, option_index)
                    .expect("valid form option callback data");
                assert_eq!(data, format!("fo:{key}:{option_index}"));
                assert!(data.len() <= CALLBACK_DATA_MAX_BYTES);
                assert_eq!(
                    CallbackAction::parse_callback_data(&data),
                    Some((
                        CallbackAction::FormOption,
                        key.to_owned(),
                        Some(option_index)
                    ))
                );
            }
        }
        assert_eq!(
            CallbackAction::form_option_callback_data(KEY_32, 10_000),
            Err(CallbackDataError)
        );
        assert!(
            CallbackAction::PermissionAlwaysConfirm
                .callback_data(KEY_32)
                .expect("max key fits")
                .len()
                <= CALLBACK_DATA_MAX_BYTES
        );

        for invalid in [
            "",
            "0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "ABCDEF0123456789",
            "0123456789abcdeg",
            "0123456789abcde ",
        ] {
            assert_eq!(
                CallbackAction::Queue.callback_data(invalid),
                Err(CallbackDataError),
                "{invalid:?}"
            );
        }
        assert_eq!(
            CallbackDataError.to_string(),
            "callback data requires a 16-32 character lowercase hex key"
        );
    }

    #[test]
    fn callback_actions_classify_busy_and_permission_decisions() {
        assert!(CallbackAction::Queue.is_busy_choice());
        assert!(CallbackAction::InterruptAndSend.is_busy_choice());
        for action in [
            CallbackAction::PermissionOnce,
            CallbackAction::PermissionAlways,
            CallbackAction::PermissionDeny,
            CallbackAction::PermissionAlwaysConfirm,
            CallbackAction::PermissionAlwaysDeny,
        ] {
            assert!(action.is_permission());
            assert!(!action.is_busy_choice());
            assert!(!action.is_form());
        }
        for action in [CallbackAction::FormOption, CallbackAction::FormCancel] {
            assert!(action.is_form());
            assert!(!action.is_permission());
            assert!(!action.is_busy_choice());
            assert!(!action.is_stale_message());
        }
        for action in [
            CallbackAction::StaleMessageConfirm,
            CallbackAction::StaleMessageDiscard,
        ] {
            assert!(action.is_stale_message());
            assert!(!action.is_busy_choice());
            assert!(!action.is_permission());
            assert!(!action.is_form());
            assert_eq!(action.permission_decision(), None);
        }
        assert!(!CallbackAction::Queue.is_stale_message());
        assert!(!CallbackAction::FormCancel.is_stale_message());
        assert!(!CallbackAction::PermissionOnce.is_stale_message());
        assert_eq!(CallbackAction::Queue.permission_decision(), None);
        assert_eq!(CallbackAction::InterruptAndSend.permission_decision(), None);
        assert_eq!(CallbackAction::PermissionAlways.permission_decision(), None);
        assert_eq!(
            CallbackAction::PermissionOnce.permission_decision(),
            Some(PermissionDecisionChoice::Once)
        );
        assert_eq!(
            CallbackAction::PermissionAlwaysConfirm.permission_decision(),
            Some(PermissionDecisionChoice::Always)
        );
        assert_eq!(
            CallbackAction::PermissionDeny.permission_decision(),
            Some(PermissionDecisionChoice::Reject)
        );
        assert_eq!(
            CallbackAction::PermissionAlwaysDeny.permission_decision(),
            Some(PermissionDecisionChoice::Reject)
        );
        assert_eq!(CallbackAction::FormOption.permission_decision(), None);
        assert_eq!(CallbackAction::FormCancel.permission_decision(), None);
    }

    #[test]
    fn callback_admission_accepts_valid_actions_and_exposes_safe_fields() {
        for (action, data) in [
            (CallbackAction::Queue, format!("q:{KEY_32}")),
            (CallbackAction::InterruptAndSend, format!("x:{KEY_16}")),
            (CallbackAction::PermissionOnce, format!("po:{KEY_32}")),
            (CallbackAction::PermissionAlways, format!("pa:{KEY_32}")),
            (CallbackAction::PermissionDeny, format!("pd:{KEY_32}")),
            (
                CallbackAction::PermissionAlwaysConfirm,
                format!("ya:{KEY_32}"),
            ),
            (CallbackAction::PermissionAlwaysDeny, format!("yn:{KEY_32}")),
            (CallbackAction::FormCancel, format!("fc:{KEY_32}")),
            (CallbackAction::StaleMessageConfirm, format!("sa:{KEY_32}")),
            (CallbackAction::StaleMessageDiscard, format!("sd:{KEY_16}")),
        ] {
            let query = callback(
                Some(ALLOWED_USER),
                Some(PRIVATE_CHAT),
                Some(ChatKind::Private),
                Some(&data),
            );
            let accepted = expect_callback_accepted(admit_callback(&query, ALLOWED));
            assert_eq!(accepted.callback_query_id(), "callback-77");
            assert_eq!(accepted.from_id(), ALLOWED_USER);
            assert_eq!(accepted.chat_id(), PRIVATE_CHAT);
            assert_eq!(accepted.message_id(), Some(55));
            assert_eq!(accepted.action(), action);
            assert_eq!(accepted.option_index(), None);
            assert!(data.ends_with(accepted.key()));
            assert!(!format!("{accepted:?}").contains(accepted.key()));
        }
        for (data, expected_index) in [
            (format!("fo:{KEY_16}:0"), 0),
            (format!("fo:{KEY_32}:1"), 1),
            (format!("fo:{KEY_32}:9999"), 9_999),
        ] {
            let query = callback(
                Some(ALLOWED_USER),
                Some(PRIVATE_CHAT),
                Some(ChatKind::Private),
                Some(&data),
            );
            let accepted = expect_callback_accepted(admit_callback(&query, ALLOWED));
            assert_eq!(accepted.action(), CallbackAction::FormOption);
            assert_eq!(accepted.option_index(), Some(expected_index));
            assert!(data.contains(accepted.key()));
            assert!(!format!("{accepted:?}").contains(accepted.key()));
        }
    }

    #[test]
    fn callback_admission_enforces_allowlist_before_chat_or_data() {
        let valid = format!("q:{KEY_32}");

        let missing_sender = callback(
            None,
            Some(PRIVATE_CHAT),
            Some(ChatKind::Private),
            Some(&valid),
        );
        expect_callback_rejected(
            admit_callback(&missing_sender, ALLOWED),
            CallbackRejectReason::MissingSender,
        );

        for kind in [Some(ChatKind::Private), Some(ChatKind::Group), None] {
            let stranger = callback(Some(STRANGER), Some(PRIVATE_CHAT), kind, Some(&valid));
            expect_callback_rejected(
                admit_callback(&stranger, ALLOWED),
                CallbackRejectReason::NotAllowlisted,
            );
        }

        let stranger_malformed = callback(Some(STRANGER), None, None, Some("not-valid"));
        expect_callback_rejected(
            admit_callback(&stranger_malformed, ALLOWED),
            CallbackRejectReason::NotAllowlisted,
        );
    }

    #[test]
    fn callback_admission_rejects_missing_chat_and_non_private_chats() {
        let valid = format!("q:{KEY_32}");
        let missing_chat = callback(
            Some(ALLOWED_USER),
            None,
            Some(ChatKind::Private),
            Some(&valid),
        );
        expect_callback_rejected(
            admit_callback(&missing_chat, ALLOWED),
            CallbackRejectReason::MissingChat,
        );

        for kind in [
            Some(ChatKind::Group),
            Some(ChatKind::Supergroup),
            Some(ChatKind::Channel),
            Some(ChatKind::Unknown),
            None,
        ] {
            let query = callback(Some(ALLOWED_USER), Some(-100), kind, Some(&valid));
            expect_callback_rejected(
                admit_callback(&query, ALLOWED),
                CallbackRejectReason::NotPrivateChat,
            );
        }
    }

    #[test]
    fn callback_admission_rejects_missing_overlong_and_malformed_data() {
        let too_long = format!("q:{KEY_32}extra");
        let malformed = [
            None,
            Some(""),
            Some("q"),
            Some("q:"),
            Some("c:0123456789abcdef"),
            Some("Q:0123456789abcdef"),
            Some("q:0123456789abcde"),
            Some("q:0123456789abcdef0123456789abcdef0"),
            Some("q:0123456789ABCDEF"),
            Some("q:0123456789abcdeg"),
            Some("q:0123456789abcdef:extra"),
            Some("p:0123456789abcdef"),
            Some("PO:0123456789abcdef"),
            Some("po:0123456789abcde"),
            Some("pa:0123456789abcdef0123456789abcdef0"),
            Some("pd:0123456789ABCDEF"),
            Some("ya:0123456789abcdeg"),
            Some("yn:0123456789abcdef:extra"),
            Some("fo:0123456789abcdef"),
            Some("fo:0123456789abcdef:"),
            Some("fo:0123456789abcdef:-1"),
            Some("fo:0123456789abcdef:01"),
            Some("fo:0123456789abcdef:10000"),
            Some("fo:0123456789abcdef:1:2"),
            Some("fc:0123456789abcde"),
            Some("fc:0123456789ABCDEF"),
            Some("FC:0123456789abcdef"),
            Some("fo:0123456789ABCDEF:0"),
            Some("sa:0123456789abcde"),
            Some("sa:0123456789ABCDEF"),
            Some("SA:0123456789abcdef"),
            Some("sa:0123456789abcdef:extra"),
            Some("sd:0123456789abcdef0123456789abcdef0"),
            Some("sd:0123456789abcdeg"),
            Some("sd:0123456789abcdef:1"),
            Some("sd"),
            Some(too_long.as_str()),
        ];
        for data in malformed {
            let query = callback(
                Some(ALLOWED_USER),
                Some(PRIVATE_CHAT),
                Some(ChatKind::Private),
                data,
            );
            expect_callback_rejected(
                admit_callback(&query, ALLOWED),
                CallbackRejectReason::MalformedData,
            );
        }

        let long_data = "a".repeat(CALLBACK_DATA_MAX_BYTES + 1);
        let query = callback(
            Some(ALLOWED_USER),
            Some(PRIVATE_CHAT),
            Some(ChatKind::Private),
            Some(&long_data),
        );
        expect_callback_rejected(
            admit_callback(&query, ALLOWED),
            CallbackRejectReason::MalformedData,
        );
    }

    #[test]
    fn stale_message_callbacks_are_admitted_strictly_and_redacted() {
        for (action, data) in [
            (CallbackAction::StaleMessageConfirm, format!("sa:{KEY_32}")),
            (CallbackAction::StaleMessageDiscard, format!("sd:{KEY_16}")),
        ] {
            assert!(data.len() <= CALLBACK_DATA_MAX_BYTES);
            let query = callback(
                Some(ALLOWED_USER),
                Some(PRIVATE_CHAT),
                Some(ChatKind::Private),
                Some(&data),
            );
            let accepted = expect_callback_accepted(admit_callback(&query, ALLOWED));
            assert_eq!(accepted.action(), action);
            assert_eq!(accepted.option_index(), None);
            assert!(!format!("{accepted:?}").contains(accepted.key()));
            let rendered = format!("{accepted:?}");
            assert!(rendered.contains("[REDACTED]"), "{rendered}");
        }
        for data in [
            format!("sa:{}", "a".repeat(15)),
            format!("sa:{}", "a".repeat(33)),
            format!("sd:{}", "A".repeat(32)),
            format!("SA:{KEY_32}"),
            format!("SD:{KEY_32}"),
            format!("sa:{KEY_32}:0"),
            format!("sd:{KEY_32}:extra"),
            format!("sa:{KEY_32} "),
        ] {
            let query = callback(
                Some(ALLOWED_USER),
                Some(PRIVATE_CHAT),
                Some(ChatKind::Private),
                Some(&data),
            );
            expect_callback_rejected(
                admit_callback(&query, ALLOWED),
                CallbackRejectReason::MalformedData,
            );
        }
        let stranger = callback(
            Some(STRANGER),
            Some(PRIVATE_CHAT),
            Some(ChatKind::Private),
            Some(&format!("sa:{KEY_32}")),
        );
        expect_callback_rejected(
            admit_callback(&stranger, ALLOWED),
            CallbackRejectReason::NotAllowlisted,
        );
        let group = callback(
            Some(ALLOWED_USER),
            Some(-100),
            Some(ChatKind::Group),
            Some(&format!("sa:{KEY_32}")),
        );
        expect_callback_rejected(
            admit_callback(&group, ALLOWED),
            CallbackRejectReason::NotPrivateChat,
        );
    }

    #[test]
    fn stale_message_freshness_boundary_and_clock_skew() {
        assert!(!is_message_stale(1_000, 1_300, 300));
        assert!(!is_message_stale(1_000, 1_299, 300));
        assert!(is_message_stale(1_000, 1_301, 300));
        assert!(!is_message_stale(2_000, 1_000, 300));
        assert!(!is_message_stale(1_000, 1_000, 300));
        assert!(!is_message_stale(1_000, 1_300, u64::MAX));
        assert!(is_message_stale(1_000, 1_300, 0));
        assert!(is_message_stale(1_000, 1_001, 0));
        assert!(is_message_stale(i64::MIN, i64::MAX, 300));
        assert!(!is_message_stale(i64::MAX, i64::MIN, u64::MAX));
        assert!(!is_message_stale(0, 86_400, 86_400));
        assert!(is_message_stale(0, 86_401, 86_400));
    }

    #[test]
    fn form_callbacks_enforce_admission_and_strict_option_indices() {
        let option_data = format!("fo:{KEY_32}:2");
        let query = callback(
            Some(ALLOWED_USER),
            Some(PRIVATE_CHAT),
            Some(ChatKind::Private),
            Some(&option_data),
        );
        let accepted = expect_callback_accepted(admit_callback(&query, ALLOWED));
        assert_eq!(accepted.action(), CallbackAction::FormOption);
        assert_eq!(accepted.key(), KEY_32);
        assert_eq!(accepted.option_index(), Some(2));
        assert!(!format!("{accepted:?}").contains(KEY_32));

        let cancel_data = format!("fc:{KEY_32}");
        let query = callback(
            Some(ALLOWED_USER),
            Some(PRIVATE_CHAT),
            Some(ChatKind::Private),
            Some(&cancel_data),
        );
        let accepted = expect_callback_accepted(admit_callback(&query, ALLOWED));
        assert_eq!(accepted.action(), CallbackAction::FormCancel);
        assert_eq!(accepted.option_index(), None);

        let stranger = callback(
            Some(STRANGER),
            Some(PRIVATE_CHAT),
            Some(ChatKind::Private),
            Some(&option_data),
        );
        expect_callback_rejected(
            admit_callback(&stranger, ALLOWED),
            CallbackRejectReason::NotAllowlisted,
        );
        let group = callback(
            Some(ALLOWED_USER),
            Some(-100),
            Some(ChatKind::Group),
            Some(&option_data),
        );
        expect_callback_rejected(
            admit_callback(&group, ALLOWED),
            CallbackRejectReason::NotPrivateChat,
        );
        for malformed in [
            format!("fo:{KEY_32}"),
            format!("fo:{KEY_32}:"),
            format!("fo:{KEY_32}:-1"),
            format!("fo:{KEY_32}:01"),
            format!("fo:{KEY_32}:1.0"),
            format!("fo:{KEY_32}:10000"),
            format!("fo:{KEY_32}:1:extra"),
            format!("fo:{}:0", "A".repeat(32)),
            format!("fc:{}", "a".repeat(15)),
            format!("fc:{}", "a".repeat(33)),
            format!("fo:{KEY_32}:0{}", " ".repeat(20)),
        ] {
            let query = callback(
                Some(ALLOWED_USER),
                Some(PRIVATE_CHAT),
                Some(ChatKind::Private),
                Some(&malformed),
            );
            expect_callback_rejected(
                admit_callback(&query, ALLOWED),
                CallbackRejectReason::MalformedData,
            );
        }
        for key in [
            "",
            "0123456789abcde",
            "0123456789abcdef0123456789abcdef0",
            "ABCDEF0123456789",
            "0123456789abcdeg",
        ] {
            assert_eq!(
                CallbackAction::form_option_callback_data(key, 0),
                Err(CallbackDataError)
            );
        }
    }

    #[test]
    fn callback_debug_outputs_redact_data_and_keys() {
        let data = format!("x:{KEY_32}");
        let query = callback(
            Some(ALLOWED_USER),
            Some(PRIVATE_CHAT),
            Some(ChatKind::Private),
            Some(&data),
        );
        let rendered = format!("{query:?}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(!rendered.contains(KEY_32), "{rendered}");
        assert!(!rendered.contains(&data), "{rendered}");

        let accepted = expect_callback_accepted(admit_callback(&query, ALLOWED));
        let rendered = format!("{accepted:?}");
        assert!(rendered.contains("[REDACTED]"), "{rendered}");
        assert!(!rendered.contains(KEY_32), "{rendered}");

        let reason = CallbackRejectReason::MalformedData;
        assert_eq!(reason.to_string(), "callback data is malformed");
        assert!(!format!("{reason:?}").contains(KEY_32));
    }

    #[test]
    fn stopped_generation_admission_accepts_allowlisted_private_chat() {
        let update = StoppedGenerationUpdate {
            update_id: 77,
            chat_id: Some(PRIVATE_CHAT),
            chat_kind: Some(ChatKind::Private),
            draft_id: Some(7),
            message_thread_id: Some(42),
        };
        let accepted = match admit_stopped_generation(&update, ALLOWED) {
            StoppedGenerationAdmission::Accepted(accepted) => accepted,
            StoppedGenerationAdmission::Rejected(reason) => {
                panic!("expected accepted stopped update, got rejection: {reason}")
            }
        };
        assert_eq!(accepted.update_id(), 77);
        assert_eq!(accepted.chat_id(), PRIVATE_CHAT);
        assert_eq!(accepted.draft_id(), 7);
        assert_eq!(accepted.message_thread_id(), Some(42));
        assert_eq!(
            format!("{accepted:?}"),
            "AcceptedStoppedGeneration { update_id: 77, chat_id: 123456789, draft_id: 7, message_thread_id: Some(42) }"
        );

        let without_thread = StoppedGenerationUpdate {
            update_id: 78,
            chat_id: Some(OTHER_ALLOWED_USER as i64),
            chat_kind: Some(ChatKind::Private),
            draft_id: Some(1),
            message_thread_id: None,
        };
        let accepted = match admit_stopped_generation(&without_thread, ALLOWED) {
            StoppedGenerationAdmission::Accepted(accepted) => accepted,
            StoppedGenerationAdmission::Rejected(reason) => {
                panic!("expected accepted stopped update, got rejection: {reason}")
            }
        };
        assert_eq!(accepted.chat_id(), OTHER_ALLOWED_USER as i64);
        assert_eq!(accepted.message_thread_id(), None);
    }

    #[test]
    fn stopped_generation_admission_rejects_strangers_and_non_private_chats() {
        let stranger = StoppedGenerationUpdate {
            update_id: 80,
            chat_id: Some(STRANGER as i64),
            chat_kind: Some(ChatKind::Private),
            draft_id: Some(7),
            message_thread_id: None,
        };
        assert_eq!(
            admit_stopped_generation(&stranger, ALLOWED),
            StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::NotAllowlisted)
        );
        let allowed_but_empty_allowlist = StoppedGenerationUpdate {
            update_id: 81,
            chat_id: Some(ALLOWED_USER as i64),
            chat_kind: Some(ChatKind::Private),
            draft_id: Some(7),
            message_thread_id: None,
        };
        assert_eq!(
            admit_stopped_generation(&allowed_but_empty_allowlist, &[]),
            StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::NotAllowlisted)
        );

        for chat_kind in [
            Some(ChatKind::Group),
            Some(ChatKind::Supergroup),
            Some(ChatKind::Channel),
            Some(ChatKind::Unknown),
            None,
        ] {
            for chat_id in [PRIVATE_CHAT, -100_123_456] {
                let update = StoppedGenerationUpdate {
                    update_id: 82,
                    chat_id: Some(chat_id),
                    chat_kind,
                    draft_id: Some(7),
                    message_thread_id: None,
                };
                assert_eq!(
                    admit_stopped_generation(&update, ALLOWED),
                    StoppedGenerationAdmission::Rejected(
                        StoppedGenerationRejectReason::NotPrivateChat
                    ),
                    "chat_kind={chat_kind:?} chat_id={chat_id}"
                );
            }
        }

        let missing_chat_kind = StoppedGenerationUpdate {
            update_id: 83,
            chat_id: None,
            chat_kind: Some(ChatKind::Private),
            draft_id: Some(7),
            message_thread_id: None,
        };
        assert_eq!(
            admit_stopped_generation(&missing_chat_kind, ALLOWED),
            StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::MissingChat)
        );
        let reason = StoppedGenerationRejectReason::NotAllowlisted;
        assert_eq!(
            reason.to_string(),
            "stopped generation chat is not allowlisted"
        );
        assert!(!format!("{reason:?}").contains(&PRIVATE_CHAT.to_string()));
    }

    #[test]
    fn stopped_generation_admission_rejects_missing_and_malformed_draft_and_chat() {
        for chat_id in [Some(0), Some(-1), Some(i64::MIN)] {
            let update = StoppedGenerationUpdate {
                update_id: 90,
                chat_id,
                chat_kind: Some(ChatKind::Private),
                draft_id: Some(7),
                message_thread_id: None,
            };
            assert_eq!(
                admit_stopped_generation(&update, ALLOWED),
                StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::MissingChat),
                "chat_id={chat_id:?}"
            );
        }
        for draft_id in [None, Some(0), Some(-1), Some(i64::MIN)] {
            let update = StoppedGenerationUpdate {
                update_id: 91,
                chat_id: Some(PRIVATE_CHAT),
                chat_kind: Some(ChatKind::Private),
                draft_id,
                message_thread_id: None,
            };
            assert_eq!(
                admit_stopped_generation(&update, ALLOWED),
                StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::InvalidDraftId),
                "draft_id={draft_id:?}"
            );
        }
        let stranger_with_bad_draft = StoppedGenerationUpdate {
            update_id: 92,
            chat_id: Some(STRANGER as i64),
            chat_kind: Some(ChatKind::Private),
            draft_id: None,
            message_thread_id: None,
        };
        assert_eq!(
            admit_stopped_generation(&stranger_with_bad_draft, ALLOWED),
            StoppedGenerationAdmission::Rejected(StoppedGenerationRejectReason::NotAllowlisted)
        );
        let debug = format!(
            "{:?}",
            StoppedGenerationUpdate {
                update_id: 93,
                chat_id: Some(PRIVATE_CHAT),
                chat_kind: Some(ChatKind::Private),
                draft_id: Some(7),
                message_thread_id: Some(5),
            }
        );
        assert!(debug.contains("StoppedGenerationUpdate"));
        assert!(debug.contains("draft_id: Some(7)"));
        for reason in [
            StoppedGenerationRejectReason::MissingChat,
            StoppedGenerationRejectReason::NotAllowlisted,
            StoppedGenerationRejectReason::NotPrivateChat,
            StoppedGenerationRejectReason::InvalidDraftId,
        ] {
            assert!(!reason.to_string().contains("123456789"));
        }
    }

    #[test]
    fn admitted_attachment_metadata_is_accessor_only_and_redacted_in_debug() {
        use crate::attachment::{ImageAttachment, ImageMime, MessageAttachment};

        let attachment = ImageAttachment {
            file_id: "file-id-secret-token".to_owned(),
            mime: ImageMime::Png,
            file_size: Some(2048),
            file_name: Some("secret-caption-name.png".to_owned()),
        };
        let mut update = message(
            Some(ALLOWED_USER),
            ChatKind::Private,
            Some("/new secret caption"),
        );
        update.attachment = Some(MessageAttachment::Image(attachment.clone()));

        let Admission::Accepted(accepted) = admit_update(&update, ALLOWED) else {
            panic!("owner should be admitted");
        };
        assert_eq!(accepted.image_attachment(), Some(&attachment));
        assert_eq!(accepted.attachment(), update.attachment.as_ref());
        assert_eq!(accepted.text(), Some("/new secret caption"));

        // Captions on image messages are prompt text, never slash commands.
        assert_eq!(accepted.command_parse(), CommandParse::PlainText);
        assert_eq!(accepted.command(), None);

        for debug in [format!("{update:?}"), format!("{accepted:?}")] {
            assert!(!debug.contains("file-id-secret-token"), "{debug}");
            assert!(!debug.contains("secret-caption-name.png"), "{debug}");
            assert!(!debug.contains("/new secret caption"), "{debug}");
            assert!(debug.contains("[REDACTED]"), "{debug}");
        }

        // Text-only messages still parse commands normally.
        let text_only = message(Some(ALLOWED_USER), ChatKind::Private, Some("/new"));
        let Admission::Accepted(accepted) = admit_update(&text_only, ALLOWED) else {
            panic!("owner should be admitted");
        };
        assert_eq!(accepted.attachment(), None);
        assert!(matches!(
            accepted.command_parse(),
            CommandParse::Command(Command::New)
        ));
    }

    #[test]
    fn attachment_strangers_and_groups_are_rejected_without_exposing_metadata() {
        use crate::attachment::{ImageAttachment, ImageMime, MessageAttachment};

        let attachment = ImageAttachment {
            file_id: "stranger-file-id".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: Some(10),
            file_name: None,
        };
        let mut stranger = message(Some(STRANGER), ChatKind::Private, Some("caption"));
        stranger.attachment = Some(MessageAttachment::Image(attachment));
        assert_eq!(
            admit_update(&stranger, ALLOWED),
            Admission::Rejected(RejectReason::NotAllowlisted)
        );

        let mut group = message(Some(ALLOWED_USER), ChatKind::Group, Some("caption"));
        group.attachment = Some(MessageAttachment::Unsupported);
        assert_eq!(
            admit_update(&group, ALLOWED),
            Admission::Rejected(RejectReason::NotPrivateChat)
        );

        // Missing sender is rejected before private-chat checks as well.
        let mut missing = message(None, ChatKind::Private, None);
        missing.attachment = Some(MessageAttachment::Unsupported);
        assert_eq!(
            admit_update(&missing, ALLOWED),
            Admission::Rejected(RejectReason::MissingSender)
        );
    }

    #[test]
    fn unsupported_attachment_marker_is_carried_and_caption_never_parses_as_command() {
        use crate::attachment::MessageAttachment;

        let mut update = message(
            Some(ALLOWED_USER),
            ChatKind::Private,
            Some("/status with caption"),
        );
        update.attachment = Some(MessageAttachment::Unsupported);
        let Admission::Accepted(accepted) = admit_update(&update, ALLOWED) else {
            panic!("owner should be admitted");
        };
        assert_eq!(accepted.attachment(), Some(&MessageAttachment::Unsupported));
        assert_eq!(accepted.image_attachment(), None);
        assert_eq!(accepted.command_parse(), CommandParse::PlainText);
        assert_eq!(accepted.command(), None);
    }

    #[test]
    fn album_metadata_message_id_and_media_group_id_are_carried_and_redacted() {
        use crate::attachment::{ImageAttachment, ImageMime, MessageAttachment};

        let first = ImageAttachment {
            file_id: "album-secret-id-1".to_owned(),
            mime: ImageMime::Png,
            file_size: Some(100),
            file_name: Some("album-secret-1.png".to_owned()),
        };
        let second = ImageAttachment {
            file_id: "album-secret-id-2".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: Some(200),
            file_name: Some("album-secret-2.jpg".to_owned()),
        };
        let mut update = message(
            Some(ALLOWED_USER),
            ChatKind::Private,
            Some("/status caption is not a command"),
        );
        update.message_id = Some(77);
        update.media_group_id = Some("AgAA-album_group_1".to_owned());
        update.attachment = Some(MessageAttachment::Album(vec![
            first.clone(),
            second.clone(),
        ]));

        let Admission::Accepted(accepted) = admit_update(&update, ALLOWED) else {
            panic!("owner should be admitted");
        };
        assert_eq!(accepted.message_id(), Some(77));
        assert_eq!(accepted.media_group_id(), Some("AgAA-album_group_1"));
        assert_eq!(accepted.image_attachment(), None);
        assert_eq!(
            accepted.image_attachments(),
            Some([first.clone(), second].as_slice())
        );
        assert_eq!(accepted.stored_attachments().len(), 2);
        assert_eq!(accepted.command_parse(), CommandParse::PlainText);
        assert_eq!(accepted.command(), None);

        let debug = format!("{update:?} {accepted:?}");
        for secret in [
            "album-secret-id-1",
            "album-secret-id-2",
            "album-secret-1.png",
            "album-secret-2.jpg",
            "/status caption is not a command",
        ] {
            assert!(!debug.contains(secret), "leaked {secret}: {debug}");
        }

        // Malformed media_group_id never reaches an accepted update.
        update.media_group_id = Some("bad group id".to_owned());
        let Admission::Accepted(accepted) = admit_update(&update, ALLOWED) else {
            panic!("owner should be admitted");
        };
        assert_eq!(accepted.media_group_id(), None);
    }

    #[test]
    fn admitted_pdf_metadata_is_accessor_only_redacted_and_caption_is_plain_text() {
        use crate::attachment::{MediaAttachment, MessageAttachment, PdfAttachment};

        let attachment = PdfAttachment {
            file_id: "pdf-file-id-secret".to_owned(),
            file_size: Some(2048),
            file_name: Some("secret-report.pdf".to_owned()),
        };
        let mut update = message(
            Some(ALLOWED_USER),
            ChatKind::Private,
            Some("/new secret pdf caption"),
        );
        update.attachment = Some(MessageAttachment::Pdf(attachment.clone()));
        let Admission::Accepted(accepted) = admit_update(&update, ALLOWED) else {
            panic!("owner should be admitted");
        };
        assert_eq!(accepted.pdf_attachment(), Some(&attachment));
        assert_eq!(accepted.attachment(), update.attachment.as_ref());
        assert_eq!(accepted.image_attachment(), None);
        assert_eq!(accepted.image_attachments(), None);
        assert_eq!(
            accepted.stored_attachments(),
            vec![MediaAttachment::Pdf(attachment)]
        );
        assert_eq!(accepted.command_parse(), CommandParse::PlainText);
        assert_eq!(accepted.command(), None);
        for debug in [format!("{update:?}"), format!("{accepted:?}")] {
            for secret in [
                "pdf-file-id-secret",
                "secret-report.pdf",
                "/new secret pdf caption",
            ] {
                assert!(!debug.contains(secret), "leaked {secret}: {debug}");
            }
            assert!(debug.contains("[REDACTED]"), "{debug}");
        }

        // Strangers and groups are rejected before PDF metadata is exposed.
        let mut stranger = update.clone();
        stranger.from_id = Some(STRANGER);
        assert_eq!(
            admit_update(&stranger, ALLOWED),
            Admission::Rejected(RejectReason::NotAllowlisted)
        );
        let mut group = update;
        group.chat_kind = ChatKind::Group;
        assert_eq!(
            admit_update(&group, ALLOWED),
            Admission::Rejected(RejectReason::NotPrivateChat)
        );
    }

    #[test]
    fn admitted_voice_metadata_is_accessor_only_redacted_and_caption_is_plain_text() {
        use crate::attachment::{MediaAttachment, MessageAttachment, VoiceAttachment};

        let attachment = VoiceAttachment {
            file_id: "voice-file-id-secret".to_owned(),
            file_size: Some(4096),
            duration_secs: 42,
        };
        let mut update = message(
            Some(ALLOWED_USER),
            ChatKind::Private,
            Some("/new secret voice caption"),
        );
        update.attachment = Some(MessageAttachment::Voice(attachment.clone()));
        let Admission::Accepted(accepted) = admit_update(&update, ALLOWED) else {
            panic!("owner should be admitted");
        };
        assert_eq!(accepted.voice_attachment(), Some(&attachment));
        assert_eq!(accepted.attachment(), update.attachment.as_ref());
        assert_eq!(accepted.image_attachment(), None);
        assert_eq!(accepted.image_attachments(), None);
        assert_eq!(accepted.pdf_attachment(), None);
        assert_eq!(
            accepted.stored_attachments(),
            vec![MediaAttachment::Voice(attachment)]
        );
        assert_eq!(accepted.command_parse(), CommandParse::PlainText);
        assert_eq!(accepted.command(), None);
        for debug in [format!("{update:?}"), format!("{accepted:?}")] {
            for secret in ["voice-file-id-secret", "/new secret voice caption"] {
                assert!(!debug.contains(secret), "leaked {secret}: {debug}");
            }
            assert!(debug.contains("[REDACTED]"), "{debug}");
        }

        let mut stranger = update.clone();
        stranger.from_id = Some(STRANGER);
        assert_eq!(
            admit_update(&stranger, ALLOWED),
            Admission::Rejected(RejectReason::NotAllowlisted)
        );
        let mut group = update;
        group.chat_kind = ChatKind::Group;
        assert_eq!(
            admit_update(&group, ALLOWED),
            Admission::Rejected(RejectReason::NotPrivateChat)
        );
    }
}
