//! Pure ingress admission and command parsing for Telegram updates.
//!
//! This module performs no I/O and has no external dependencies. Every
//! incoming message update must pass through [`admit_update`] before its text
//! is parsed as a command or handed to any backend. Every callback query must
//! pass through [`admit_callback`] before its callback data is parsed or
//! acted upon. Both checks the allowlist by numeric `from.id` first and
//! require a personal chat; message text and callback data are never stored in
//! rejection reasons and never logged here.

use std::fmt;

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
/// `text` so message content cannot leak through formatting.
#[derive(Clone, PartialEq, Eq)]
pub struct MessageUpdate {
    /// Telegram update identifier.
    pub update_id: i64,
    /// Numeric Telegram sender identifier, when present and valid.
    pub from_id: Option<u64>,
    /// Numeric Telegram chat identifier.
    pub chat_id: i64,
    /// Kind of chat the message was sent in.
    pub chat_kind: ChatKind,
    /// Message text, when the message has text; never included in rejection reasons.
    pub text: Option<String>,
    /// Telegram `message.date` value as a Unix timestamp.
    pub message_date: i64,
}

impl fmt::Debug for MessageUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MessageUpdate")
            .field("update_id", &self.update_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("chat_kind", &self.chat_kind)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("message_date", &self.message_date)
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
/// `text`.
#[derive(Clone, PartialEq, Eq)]
pub struct AcceptedUpdate {
    update_id: i64,
    from_id: u64,
    chat_id: i64,
    text: Option<String>,
    message_date: i64,
}

impl AcceptedUpdate {
    /// Telegram update identifier.
    pub const fn update_id(&self) -> i64 {
        self.update_id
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

    /// Parses a Phase 2.1 command from the admitted message text.
    pub fn command(&self) -> Option<Command> {
        self.text().and_then(parse_command)
    }
}

impl fmt::Debug for AcceptedUpdate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AcceptedUpdate")
            .field("update_id", &self.update_id)
            .field("from_id", &self.from_id)
            .field("chat_id", &self.chat_id)
            .field("text", &self.text.as_ref().map(|_| "[REDACTED]"))
            .field("message_date", &self.message_date)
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
        from_id,
        chat_id: update.chat_id,
        text: update.text.clone(),
        message_date: update.message_date,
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
            Self::PermissionAlways | Self::Queue | Self::InterruptAndSend => None,
        }
    }

    /// Builds compact callback data (`<prefix>:<key>`).
    ///
    /// The key must be 16–32 lowercase ASCII hex characters, so the resulting
    /// callback data is at most 34 bytes and always within Telegram's 64-byte
    /// limit.
    ///
    /// # Errors
    ///
    /// Returns [`CallbackDataError`] when `key` is not valid lowercase hex of
    /// the required length.
    pub fn callback_data(self, key: &str) -> Result<String, CallbackDataError> {
        validate_pending_key(key)?;
        Ok(format!("{}:{key}", self.prefix()))
    }

    /// Parses compact callback data produced by [`Self::callback_data`].
    ///
    /// Returns `None` for malformed data, unknown action prefixes, uppercase
    /// keys, wrong key lengths, or data longer than
    /// [`CALLBACK_DATA_MAX_BYTES`].
    pub fn parse_callback_data(data: &str) -> Option<(Self, String)> {
        if data.is_empty() || data.len() > CALLBACK_DATA_MAX_BYTES {
            return None;
        }
        let (prefix, key) = data.split_once(':')?;
        validate_pending_key(key).ok()?;
        let action = match prefix {
            "q" => Self::Queue,
            "x" => Self::InterruptAndSend,
            "po" => Self::PermissionOnce,
            "pa" => Self::PermissionAlways,
            "pd" => Self::PermissionDeny,
            "ya" => Self::PermissionAlwaysConfirm,
            "yn" => Self::PermissionAlwaysDeny,
            _ => return None,
        };
        Some((action, key.to_owned()))
    }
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
    let Some((action, key)) = CallbackAction::parse_callback_data(data) else {
        return CallbackAdmission::Rejected(CallbackRejectReason::MalformedData);
    };
    CallbackAdmission::Accepted(AcceptedCallback {
        callback_query_id: query.callback_query_id.clone(),
        from_id,
        chat_id,
        message_id: query.message_id,
        action,
        key,
    })
}

/// Commands supported in Phase 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// `/start`
    Start,
    /// `/help`
    Help,
    /// `/new`
    New,
    /// `/status`
    Status,
    /// `/cancel` (with `/stop` as an alias)
    Cancel,
}

impl Command {
    /// Returns the slash-prefixed command text.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "/start",
            Self::Help => "/help",
            Self::New => "/new",
            Self::Status => "/status",
            Self::Cancel => "/cancel",
        }
    }
}

/// Parses one of the supported slash commands from message text.
///
/// `/stop` is accepted as an alias for `/cancel` and parses to
/// [`Command::Cancel`].
///
/// The parser is deliberately strict:
///
/// - Leading and trailing whitespace around the command is ignored.
/// - The command name must be lowercase (`/start`, not `/START`).
/// - An optional Telegram bot suffix is accepted on the command token, such
///   as `/start@ghost_link_bot`; the suffix must be non-empty ASCII
///   alphanumeric or underscore characters.
/// - Any trailing arguments or additional tokens make the input non-command
///   text for these no-argument commands.
/// - Unknown commands, plain text, empty input, and prefixes such as
///   `/startle` return `None`.
///
/// Callers must only invoke this for updates admitted by [`admit_update`];
/// [`AcceptedUpdate::command`] enforces that path.
pub fn parse_command(text: &str) -> Option<Command> {
    let mut tokens = text.split_whitespace();
    let token = tokens.next()?;
    if tokens.next().is_some() {
        return None;
    }

    let command = token.strip_prefix('/')?;
    let name = match command.split_once('@') {
        Some((name, bot_name)) => {
            let valid_bot_name = !bot_name.is_empty()
                && bot_name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_');
            if !valid_bot_name {
                return None;
            }
            name
        }
        None => command,
    };

    match name {
        "start" => Some(Command::Start),
        "help" => Some(Command::Help),
        "new" => Some(Command::New),
        "status" => Some(Command::Status),
        "cancel" | "stop" => Some(Command::Cancel),
        _ => None,
    }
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
            from_id,
            chat_id: PRIVATE_CHAT,
            chat_kind,
            text: text.map(str::to_owned),
            message_date: 1_767_000_000,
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
        ] {
            let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(text));
            let accepted = expect_accepted(admit_update(&update, ALLOWED));

            assert_eq!(accepted.command(), Some(expected));
            assert_eq!(parse_command(text), Some(expected));
            assert_eq!(expected.as_str(), text);
        }
        assert_eq!(parse_command("/stop"), Some(Command::Cancel));
        assert_eq!(Command::Cancel.as_str(), "/cancel");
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
        ] {
            for key in [KEY_16, KEY_32] {
                let data = action.callback_data(key).expect("valid callback data");
                assert_eq!(data, format!("{prefix}:{key}"));
                assert!(data.len() <= CALLBACK_DATA_MAX_BYTES);
                assert_eq!(
                    CallbackAction::parse_callback_data(&data),
                    Some((action, key.to_owned()))
                );
            }
            assert_eq!(
                action.callback_data(KEY_32).expect("max key fits").len(),
                prefix.len() + 1 + KEY_32.len()
            );
        }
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
        }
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
            assert!(data.ends_with(accepted.key()));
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
}
