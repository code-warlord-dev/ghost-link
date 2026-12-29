//! Domain model and ports for GhostLink.
//!
//! This crate holds the run state machine, confirmation policy, and pure
//! business logic. It stays independent of Telegram, OpenCode, and SQLite so
//! it can be tested with fakes. Most of the implementation lands in later
//! phases; Phase 1.1 adds the [`Redacted`] wrapper used for secret values.

pub mod redact;

pub use redact::Redacted;
