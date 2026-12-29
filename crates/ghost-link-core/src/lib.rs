//! Domain model and ports for GhostLink.
//!
//! This crate holds the run state machine, confirmation policy, and pure
//! business logic. It stays independent of Telegram, OpenCode, and SQLite so
//! it can be tested with fakes. The implementation lands in later phases; for
//! now this is an empty skeleton.
