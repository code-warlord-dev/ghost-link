//! Domain model and ports for GhostLink.
//!
//! This crate holds the run state machine, confirmation policy, and pure
//! business logic. It stays independent of Telegram, OpenCode, and SQLite so
//! it can be tested with fakes. Phase 1.1 adds the [`Redacted`] wrapper used
//! for secret values; Phase 2.1a adds pure ingress admission and Phase 2.1
//! command parsing in [`ingress`]; Phase 2.3a adds the pure run state machine
//! and prompt dispatch decisions in [`run`].

pub mod ingress;
pub mod redact;
pub mod run;

pub use ingress::{
    AcceptedCallback, AcceptedUpdate, Admission, CALLBACK_DATA_MAX_BYTES, CallbackAction,
    CallbackAdmission, CallbackDataError, CallbackQueryUpdate, CallbackRejectReason, ChatKind,
    Command, MAX_FORM_OPTION_INDEX, MessageUpdate, PENDING_ACTION_KEY_MAX_LEN,
    PENDING_ACTION_KEY_MIN_LEN, PermissionDecisionChoice, RejectReason, admit_callback,
    admit_update, parse_command,
};
pub use redact::Redacted;
pub use run::{
    BusyChoice, BusyChoiceRequired, DispatchState, ParseRunStatusError, PromptAction, RunStatus,
    RunTransitionError, decide_prompt_action,
};
