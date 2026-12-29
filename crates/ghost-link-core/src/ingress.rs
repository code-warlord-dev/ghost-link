//! Pure ingress admission and command parsing for Telegram updates.
//!
//! This module performs no I/O and has no external dependencies. Every
//! incoming message update must pass through [`admit_update`] before its text
//! is parsed as a command or handed to any backend. Admission checks the
//! allowlist by numeric `from.id` first and requires a personal chat; message
//! text is never stored in a rejection reason and never logged here.

use std::fmt;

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

/// Commands supported in Phase 2.1.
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
}

impl Command {
    /// Returns the slash-prefixed command text.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Start => "/start",
            Self::Help => "/help",
            Self::New => "/new",
            Self::Status => "/status",
        }
    }
}

/// Parses one of the Phase 2.1 commands from message text.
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
        ] {
            let update = message(Some(ALLOWED_USER), ChatKind::Private, Some(text));
            let accepted = expect_accepted(admit_update(&update, ALLOWED));

            assert_eq!(accepted.command(), Some(expected));
            assert_eq!(parse_command(text), Some(expected));
            assert_eq!(expected.as_str(), text);
        }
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
    }

    #[test]
    fn parse_command_rejects_extra_arguments_and_uppercase_commands() {
        for text in [
            "/start payload",
            "/help me",
            "/new now",
            "/status all",
            "/start@ghost_link_bot extra",
            "/START",
            "/Help",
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
            "", "   ", "hello", "start", "/unknown", "//start", "/ start", "/startle", "/helpme",
            "/cancel", "/stop",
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
}
