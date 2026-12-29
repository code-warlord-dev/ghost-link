//! Telegram Bot API transport adapter for GhostLink.
//!
//! Phase 2.1a provides a thin outbound Bot API client for `deleteWebhook`,
//! `setMyCommands`, `getUpdates`, and `sendMessage`, plus typed update
//! mapping. The client never includes the bot token in errors or debug
//! output. Pure ingress admission and command parsing live in
//! [`ghost_link_core`]. The long-polling loop, SQLite inbox, single-instance
//! lock, message rendering, inline keyboards, and outbox land in later phases.

mod client;
mod error;
mod types;

pub use client::TelegramClient;
pub use error::TelegramError;
pub use types::{BotCommand, Update};
pub use url::Url;
