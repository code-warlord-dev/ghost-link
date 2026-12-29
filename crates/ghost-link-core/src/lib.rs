//! Domain model and ports for GhostLink.
//!
//! This crate holds the run state machine, confirmation policy, and pure
//! business logic. It stays independent of Telegram, OpenCode, and SQLite so
//! it can be tested with fakes. Phase 1.1 adds the [`Redacted`] wrapper used
//! for secret values; Phase 2.1a adds pure ingress admission and Phase 2.1
//! command parsing in [`ingress`]. Most of the remaining implementation lands
//! in later phases.

pub mod ingress;
pub mod redact;

pub use ingress::{
    AcceptedUpdate, Admission, ChatKind, Command, MessageUpdate, RejectReason, admit_update,
    parse_command,
};
pub use redact::Redacted;
