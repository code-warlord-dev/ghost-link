//! Pure run state machine and prompt dispatch decisions.
//!
//! This module performs no I/O and has no external dependencies. It models the
//! lifecycle of one GhostLink run (a prompt sent to an OpenCode session) and
//! the decisions needed to preserve two security invariants:
//!
//! - One active run per session: a new prompt never starts a second run while
//!   a run is active; the user must choose Queue or Interrupt and send.
//! - A prompt is never replayed automatically after an uncertain dispatch.
//!
//! "Idle" is not a stored run status: the absence of an active run means the
//! session is idle.

use std::fmt;
use std::str::FromStr;

/// Lifecycle status of a run.
///
/// A run starts as [`RunStatus::Running`]. While the agent waits for user input
/// it can move to [`RunStatus::AwaitingInput`] and back to `Running`. Terminal
/// statuses ([`RunStatus::Done`], [`RunStatus::Failed`], [`RunStatus::Aborted`])
/// have no outgoing transitions; terminal runs are never revived.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RunStatus {
    /// The backend is executing the run.
    Running,
    /// The backend is waiting for a user answer or confirmation.
    AwaitingInput,
    /// The run finished successfully.
    Done,
    /// The run failed.
    Failed,
    /// The run was cancelled or interrupted.
    Aborted,
}

impl RunStatus {
    /// All statuses in lifecycle order (active first, then terminal).
    pub const ALL: [Self; 5] = [
        Self::Running,
        Self::AwaitingInput,
        Self::Done,
        Self::Failed,
        Self::Aborted,
    ];

    /// Returns `true` when the run is still active (`running` or `awaiting_input`).
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Running | Self::AwaitingInput)
    }

    /// Returns `true` when the run has finished (`done`, `failed`, or `aborted`).
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Aborted)
    }

    /// Returns `true` when moving from `self` to `next` is allowed.
    ///
    /// Allowed transitions:
    ///
    /// - `running` → `awaiting_input`, `done`, `failed`, `aborted`
    /// - `awaiting_input` → `running`, `failed`, `aborted`
    /// - terminal statuses have no outgoing transitions
    ///
    /// Self-transitions are not allowed. A repeated status update is a no-op
    /// for the caller to skip after inspecting the current status, not a state
    /// change.
    pub const fn can_transition_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Running,
                Self::AwaitingInput | Self::Done | Self::Failed | Self::Aborted
            ) | (
                Self::AwaitingInput,
                Self::Running | Self::Failed | Self::Aborted
            )
        )
    }

    /// Applies a transition or returns [`RunTransitionError`].
    pub const fn transition(self, next: Self) -> Result<Self, RunTransitionError> {
        if self.can_transition_to(next) {
            Ok(next)
        } else {
            Err(RunTransitionError {
                from: self,
                to: next,
            })
        }
    }

    /// Lowercase status string used by storage and logs.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Running => "running",
            Self::AwaitingInput => "awaiting_input",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Aborted => "aborted",
        }
    }
}

impl fmt::Display for RunStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for RunStatus {
    type Err = ParseRunStatusError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "running" => Ok(Self::Running),
            "awaiting_input" => Ok(Self::AwaitingInput),
            "done" => Ok(Self::Done),
            "failed" => Ok(Self::Failed),
            "aborted" => Ok(Self::Aborted),
            _ => Err(ParseRunStatusError),
        }
    }
}

impl TryFrom<&str> for RunStatus {
    type Error = ParseRunStatusError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        value.parse()
    }
}

/// Error returned when an invalid run status string is parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParseRunStatusError;

impl fmt::Display for ParseRunStatusError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("unknown run status")
    }
}

impl std::error::Error for ParseRunStatusError {}

/// Error returned when a run transition is not allowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RunTransitionError {
    /// Current status of the run.
    pub from: RunStatus,
    /// Requested next status.
    pub to: RunStatus,
}

impl fmt::Display for RunTransitionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cannot transition run from {} to {}", self.from, self.to)
    }
}

impl std::error::Error for RunTransitionError {}

/// Explicit user choice when a prompt arrives during an active run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyChoice {
    /// Queue the prompt behind the active run.
    Queue,
    /// Interrupt the active run and send the new prompt.
    InterruptAndSend,
}

/// Action to take for an incoming prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptAction {
    /// No run is active; start a new run now.
    StartNow,
    /// An active run exists and the user chose to queue the prompt.
    Queue,
    /// An active run exists and the user chose to interrupt and send.
    InterruptAndSend,
}

/// Error returned when a prompt arrives during an active run without a user
/// choice; the caller must show Queue / Interrupt-and-send buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BusyChoiceRequired;

impl fmt::Display for BusyChoiceRequired {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("active run requires an explicit queue or interrupt-and-send choice")
    }
}

impl std::error::Error for BusyChoiceRequired {}

/// Decides what to do with a prompt given whether the session has an active
/// run and the user's explicit busy choice, if any.
///
/// - No active run: always [`PromptAction::StartNow`]; any supplied choice is
///   ignored because there is nothing to queue behind or interrupt.
/// - Active run with no choice: [`BusyChoiceRequired`]; the caller offers
///   Queue and Interrupt-and-send buttons. It must not start a second run.
/// - Active run with [`BusyChoice::Queue`] or
///   [`BusyChoice::InterruptAndSend`]: the matching action.
pub fn decide_prompt_action(
    has_active_run: bool,
    choice: Option<BusyChoice>,
) -> Result<PromptAction, BusyChoiceRequired> {
    if !has_active_run {
        return Ok(PromptAction::StartNow);
    }
    match choice {
        None => Err(BusyChoiceRequired),
        Some(BusyChoice::Queue) => Ok(PromptAction::Queue),
        Some(BusyChoice::InterruptAndSend) => Ok(PromptAction::InterruptAndSend),
    }
}

/// Certainty of prompt delivery to the backend for recovery decisions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DispatchState {
    /// The prompt was never sent; sending it is safe.
    NotSent,
    /// The request may have reached the backend but the outcome is unknown
    /// (for example a timeout or daemon crash while dispatching).
    Uncertain,
    /// The backend accepted the prompt.
    Accepted,
}

impl DispatchState {
    /// Returns `true` only for [`DispatchState::NotSent`].
    ///
    /// An uncertain or accepted prompt must never be sent again
    /// automatically; recovery asks the user or reconciles with the backend.
    pub const fn automatic_retry_allowed(self) -> bool {
        matches!(self, Self::NotSent)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        BusyChoice, BusyChoiceRequired, DispatchState, ParseRunStatusError, PromptAction,
        RunStatus, RunTransitionError, decide_prompt_action,
    };

    const ACTIVE: [RunStatus; 2] = [RunStatus::Running, RunStatus::AwaitingInput];
    const TERMINAL: [RunStatus; 3] = [RunStatus::Done, RunStatus::Failed, RunStatus::Aborted];

    #[test]
    fn active_and_terminal_flags_partition_all_statuses() {
        assert_eq!(RunStatus::ALL.len(), 5);
        for status in RunStatus::ALL {
            assert_ne!(
                status.is_active(),
                status.is_terminal(),
                "status {status} must be exactly one of active or terminal"
            );
            assert_eq!(status.is_active(), ACTIVE.contains(&status));
            assert_eq!(status.is_terminal(), TERMINAL.contains(&status));
        }
    }

    #[test]
    fn allowed_transitions_are_accepted() {
        let allowed = [
            (RunStatus::Running, RunStatus::AwaitingInput),
            (RunStatus::Running, RunStatus::Done),
            (RunStatus::Running, RunStatus::Failed),
            (RunStatus::Running, RunStatus::Aborted),
            (RunStatus::AwaitingInput, RunStatus::Running),
            (RunStatus::AwaitingInput, RunStatus::Failed),
            (RunStatus::AwaitingInput, RunStatus::Aborted),
        ];
        for (from, to) in allowed {
            assert!(from.can_transition_to(to), "{from} -> {to} must work");
            assert_eq!(from.transition(to), Ok(to));
        }
    }

    #[test]
    fn forbidden_transitions_are_rejected() {
        for from in RunStatus::ALL {
            for to in RunStatus::ALL {
                let allowed = matches!(
                    (from, to),
                    (
                        RunStatus::Running,
                        RunStatus::AwaitingInput
                            | RunStatus::Done
                            | RunStatus::Failed
                            | RunStatus::Aborted
                    ) | (
                        RunStatus::AwaitingInput,
                        RunStatus::Running | RunStatus::Failed | RunStatus::Aborted
                    )
                );
                assert_eq!(from.can_transition_to(to), allowed, "{from} -> {to}");
                if allowed {
                    assert_eq!(from.transition(to), Ok(to));
                } else {
                    let error = from
                        .transition(to)
                        .expect_err("transition must be rejected");
                    assert_eq!(
                        error,
                        RunTransitionError { from, to },
                        "error carries from/to"
                    );
                    let rendered = error.to_string();
                    assert!(rendered.contains(from.as_str()), "{rendered}");
                    assert!(rendered.contains(to.as_str()), "{rendered}");
                }
            }
        }
    }

    #[test]
    fn self_transitions_are_rejected_for_every_status() {
        for status in RunStatus::ALL {
            assert!(
                !status.can_transition_to(status),
                "self-transition {status} -> {status} must be rejected"
            );
            assert_eq!(
                status.transition(status),
                Err(RunTransitionError {
                    from: status,
                    to: status
                })
            );
        }
    }

    #[test]
    fn terminal_runs_never_revive_or_change_status() {
        for terminal in TERMINAL {
            for next in RunStatus::ALL {
                assert!(
                    !terminal.can_transition_to(next),
                    "terminal {terminal} must not transition to {next}"
                );
                assert!(terminal.transition(next).is_err());
            }
        }
    }

    #[test]
    fn awaiting_input_cannot_finish_as_done_directly() {
        assert!(!RunStatus::AwaitingInput.can_transition_to(RunStatus::Done));
    }

    #[test]
    fn status_strings_round_trip_lowercase_wire_values() {
        let expected = [
            (RunStatus::Running, "running"),
            (RunStatus::AwaitingInput, "awaiting_input"),
            (RunStatus::Done, "done"),
            (RunStatus::Failed, "failed"),
            (RunStatus::Aborted, "aborted"),
        ];
        for (status, text) in expected {
            assert_eq!(status.as_str(), text);
            assert_eq!(status.to_string(), text);
            assert_eq!(text.parse::<RunStatus>(), Ok(status));
            assert_eq!(RunStatus::try_from(text), Ok(status));
        }
    }

    #[test]
    fn unknown_status_strings_are_rejected() {
        for invalid in [
            "",
            "Running",
            "awaiting-input",
            "idle",
            "cancelled",
            " done",
        ] {
            assert_eq!(invalid.parse::<RunStatus>(), Err(ParseRunStatusError));
            assert_eq!(RunStatus::try_from(invalid), Err(ParseRunStatusError));
        }
        assert_eq!(ParseRunStatusError.to_string(), "unknown run status");
    }

    #[test]
    fn prompt_without_active_run_starts_now_regardless_of_choice() {
        for choice in [
            None,
            Some(BusyChoice::Queue),
            Some(BusyChoice::InterruptAndSend),
        ] {
            assert_eq!(
                decide_prompt_action(false, choice),
                Ok(PromptAction::StartNow)
            );
        }
    }

    #[test]
    fn prompt_with_active_run_requires_a_busy_choice() {
        let error = decide_prompt_action(true, None).expect_err("choice is required");
        assert_eq!(error, BusyChoiceRequired);
        assert!(error.to_string().contains("active run"));
    }

    #[test]
    fn prompt_with_active_run_maps_explicit_busy_choices() {
        assert_eq!(
            decide_prompt_action(true, Some(BusyChoice::Queue)),
            Ok(PromptAction::Queue)
        );
        assert_eq!(
            decide_prompt_action(true, Some(BusyChoice::InterruptAndSend)),
            Ok(PromptAction::InterruptAndSend)
        );
    }

    #[test]
    fn only_never_sent_prompts_may_be_retried_automatically() {
        assert!(DispatchState::NotSent.automatic_retry_allowed());
        assert!(!DispatchState::Uncertain.automatic_retry_allowed());
        assert!(!DispatchState::Accepted.automatic_retry_allowed());
    }
}
