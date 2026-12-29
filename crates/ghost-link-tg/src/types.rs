//! Public Bot API value types used by the thin Telegram client.

use ghost_link_core::MessageUpdate;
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

    /// Returns the Phase 2.1 command menu registered at startup.
    pub fn default_commands() -> Vec<Self> {
        vec![
            Self::new("start", "Start using GhostLink"),
            Self::new("help", "Show available commands"),
            Self::new("new", "Start a new OpenCode session"),
            Self::new("status", "Show GhostLink status"),
        ]
    }
}

/// One entry returned by `getUpdates`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Update {
    /// A message update reduced to the fields needed by ingress admission.
    Message(MessageUpdate),
    /// Any update type not handled yet, carrying only the identifier needed to
    /// advance the polling offset. This includes `callback_query`,
    /// `stopped_message_generation`, and `edited_message`.
    Unsupported {
        /// Telegram update identifier.
        update_id: i64,
    },
}
