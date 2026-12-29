//! Public Bot API value types used by the thin Telegram client.

use ghost_link_core::{CallbackQueryUpdate, MessageUpdate};
use serde::Serialize;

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

    /// Returns the command menu registered at startup.
    pub fn default_commands() -> Vec<Self> {
        vec![
            Self::new("start", "Start using GhostLink"),
            Self::new("help", "Show available commands"),
            Self::new("projects", "List trusted projects"),
            Self::new("project", "Select a trusted project"),
            Self::new("new", "Start a new OpenCode session"),
            Self::new("sessions", "List sessions in the current project"),
            Self::new("resume", "Resume a session from the current project"),
            Self::new("models", "List available models"),
            Self::new("model", "Set model for current session"),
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

/// One entry returned by `getUpdates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// A message update reduced to the fields needed by ingress admission.
    Message(MessageUpdate),
    /// A callback query update reduced to the fields needed for ingress
    /// admission and callback routing.
    CallbackQuery(CallbackQueryUpdate),
    /// Any update type not handled yet, carrying only the identifier needed to
    /// advance the polling offset. This includes `stopped_message_generation`
    /// and `edited_message`.
    Unsupported {
        /// Telegram update identifier.
        update_id: i64,
    },
}
