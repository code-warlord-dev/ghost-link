//! Public Bot API value types used by the thin Telegram client.

use ghost_link_core::{CallbackQueryUpdate, MessageUpdate, StoppedGenerationUpdate};
use serde::Serialize;

use crate::error::TelegramError;

/// Maximum length of a Bot API command name, in characters.
pub const MAX_BOT_COMMAND_NAME_CHARS: usize = 32;
/// Maximum length of a Bot API command description, in characters.
pub const MAX_BOT_COMMAND_DESCRIPTION_CHARS: usize = 256;
/// Maximum number of commands accepted by `setMyCommands`.
pub const MAX_BOT_COMMANDS: usize = 100;

/// A Telegram bot command menu entry used by `setMyCommands`.
///
/// Command names are lowercase without a leading slash, as required by the
/// Bot API (for example `start`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct BotCommand {
    /// Command name without the leading slash.
    pub command: String,
    /// Short description shown in the Telegram command menu.
    pub description: String,
}

impl BotCommand {
    /// Creates a command entry from a name and description.
    pub fn new(command: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            command: command.into(),
            description: description.into(),
        }
    }

    /// Validates Telegram Bot API command and description limits.
    ///
    /// Command names must be 1–32 lowercase ASCII letters, digits, or
    /// underscores. Descriptions must be 1–256 characters without control
    /// characters. Invalid values are rejected with a static error that never
    /// echoes the supplied command or description.
    pub fn validate(&self) -> Result<(), TelegramError> {
        if self.command.is_empty() || self.command.len() > MAX_BOT_COMMAND_NAME_CHARS {
            return Err(TelegramError::InvalidRequest(format!(
                "bot command must be 1-{MAX_BOT_COMMAND_NAME_CHARS} characters"
            )));
        }
        if !self
            .command
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        {
            return Err(TelegramError::InvalidRequest(
                "bot command must contain only lowercase ASCII letters, digits, and underscores"
                    .to_owned(),
            ));
        }
        let description_chars = self.description.chars().count();
        if self.description.trim().is_empty()
            || description_chars > MAX_BOT_COMMAND_DESCRIPTION_CHARS
        {
            return Err(TelegramError::InvalidRequest(format!(
                "bot command description must be 1-{MAX_BOT_COMMAND_DESCRIPTION_CHARS} non-whitespace characters"
            )));
        }
        if self.description.chars().any(char::is_control) {
            return Err(TelegramError::InvalidRequest(
                "bot command description must not contain control characters".to_owned(),
            ));
        }
        Ok(())
    }

    /// Returns the scoped command menu registered at startup.
    ///
    /// Contains only commands implemented by the unified daemon; every entry
    /// satisfies Telegram's command and description limits.
    pub fn default_commands() -> Vec<Self> {
        vec![
            Self::new("start", "Start using GhostLink"),
            Self::new("help", "Show available commands"),
            Self::new("mode", "Show or switch pult or bridge mode"),
            Self::new("projects", "List trusted projects"),
            Self::new("project", "Select a trusted project"),
            Self::new("new", "Start a new OpenCode session"),
            Self::new("sessions", "List sessions in the current project"),
            Self::new("resume", "Resume a session from the current project"),
            Self::new("alias", "Assign an alias to a session"),
            Self::new("aliases", "List session aliases"),
            Self::new("unalias", "Remove a session alias"),
            Self::new("models", "List available models"),
            Self::new("model", "Set model for current session"),
            Self::new("variant", "Set model variant for current session"),
            Self::new("status", "Show GhostLink status"),
            Self::new("cancel", "Cancel the active run"),
        ]
    }
}

/// One button in an inline keyboard attached to a Telegram message.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct InlineButton {
    /// Button label shown to the user.
    pub text: String,
    /// Opaque callback data (at most 64 bytes).
    pub callback_data: String,
}

impl InlineButton {
    /// Creates an inline button.
    pub fn new(text: impl Into<String>, callback_data: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            callback_data: callback_data.into(),
        }
    }
}

/// Optional Bot API flags for `sendMessageDraft`.
///
/// The flags are omitted from the JSON request when `false`. `keep_on_stop`
/// only has an effect when `can_stop` is `true`: it keeps the draft visible in
/// the chat when the user presses the Stop button.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DraftOptions {
    /// Show the user a Stop button for further drafts.
    pub can_stop: bool,
    /// Keep the draft visible in the chat when the Stop button is pressed.
    pub keep_on_stop: bool,
}

impl DraftOptions {
    /// Enables the native Stop button and keeps the draft visible on stop.
    pub const fn stoppable() -> Self {
        Self {
            can_stop: true,
            keep_on_stop: true,
        }
    }
}

/// One entry returned by `getUpdates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// A message update reduced to the fields needed by ingress admission.
    Message(MessageUpdate),
    /// A callback query update reduced to the fields needed for ingress
    /// admission and callback routing.
    CallbackQuery(CallbackQueryUpdate),
    /// A native draft-stop update reduced to identifiers and chat kind. It has
    /// no `from.id` or content; authorization uses the private `chat.id`.
    StoppedMessageGeneration(StoppedGenerationUpdate),
    /// Any update type not handled yet, carrying only the identifier needed to
    /// advance the polling offset (for example `edited_message`).
    Unsupported {
        /// Telegram update identifier.
        update_id: i64,
    },
}
