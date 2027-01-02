//! Telegram Bot API transport adapter for GhostLink.
//!
//! Provides a thin outbound Bot API client for `deleteWebhook`, scoped and
//! unscoped `setMyCommands`/`deleteMyCommands`, `getUpdates`, `sendMessage`, ephemeral `sendMessageDraft`
//! previews, formatted messages (HTML), multipart `sendDocument` uploads,
//! inline keyboards, and `answerCallbackQuery`, plus typed update mapping. The
//! client never includes the bot token in errors or debug output. Pure ingress
//! admission and command
//! parsing live in [`ghost_link_core`]. The long-polling loop, SQLite inbox,
//! and single-instance lock live in `ghost-linkd`; Markdown rendering and output
//! splitting live there as well, while outbox delivery lands in later phases.

mod client;
mod error;
mod types;

pub use client::{MAX_DRAFT_TEXT_UTF16_UNITS, MAX_RETRY_AFTER_SECS, TelegramClient, TelegramFile};
pub use error::TelegramError;
pub use ghost_link_core::{
    ImageMime, MAX_ALBUM_BYTES, MAX_ALBUM_IMAGES, MAX_IMAGE_ATTACHMENT_BYTES,
};
pub use types::{
    BotCommand, DraftOptions, InlineButton, MAX_BOT_COMMAND_DESCRIPTION_CHARS,
    MAX_BOT_COMMAND_NAME_CHARS, MAX_BOT_COMMANDS, Update,
};
pub use url::Url;
