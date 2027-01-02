//! OpenCode-aware Telegram dialogue handling and run reconciliation.
//!
//! [`Dialogue`] translates admitted Telegram updates into OpenCode session
//! creation and prompt calls, enforces one active run per session, offers
//! one-time TTL-bounded Queue / Interrupt-and-send callbacks for busy
//! sessions, dispatches locally queued follow-up prompts after a run reaches
//! a terminal state, and finalizes runs from OpenCode SSE events or
//! reconciliation. Informational replies, notices, and final answers are
//! persisted in the SQLite outbox and delivered by the background outbox
//! worker; action-bearing keyboards, permission/form UI, callback answers, and
//! streaming drafts remain direct ephemeral Telegram calls. It never logs
//! message text, prompts, callback keys, or credentials: logs carry
//! identifiers, statuses, and counts only.
//!
//! Shared state is an `Arc<Mutex<Store>>`; the mutex is never held across an
//! `.await`, so the Telegram polling loop, outbox worker, and OpenCode event
//! loop can run concurrently on the same runtime without blocking each other.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghost_link_core::{
    AcceptedCallback, AcceptedUpdate, Admission, AlbumValidationError, CallbackAction, ChatKind,
    Command, CommandError, CommandKind, CommandParse, DEFAULT_MODEL_VARIANT, ImageAttachment,
    ImageMime, MAX_ALBUM_BYTES, MAX_ALBUM_IMAGES, MAX_IMAGE_ATTACHMENT_BYTES,
    MAX_PDF_ATTACHMENT_BYTES, MAX_TRANSCRIPT_CHARS, MAX_VOICE_ATTACHMENT_BYTES, MediaAttachment,
    MessageAttachment, MessageUpdate, ModeArg, PDF_MIME, PdfAttachment, PermissionDecisionChoice,
    RunStatus, VOICE_MIME, VoiceAttachment, admit_update, is_message_stale, is_valid_alias,
    is_valid_model_id, is_valid_model_provider_id, is_valid_model_variant, is_valid_session_id,
    split_model_arg, split_model_reference, validate_album_images,
};
use ghost_link_opencode::{
    CreateSessionRequest, Delivery, FormInfo, ModelInfo, ModelRef, OpencodeClient, OpencodeError,
    PermissionDecision, PermissionRequest, PromptInputFile, PromptRequest, ServerEvent, Session,
    SessionLocation, SessionMessage, SessionTextDelta, SessionTextEnded, SessionTextStarted,
    SessionToolEvent, assistant_text, decode_form_cancelled, decode_form_created,
    decode_form_replied, decode_permission_asked, decode_permission_replied,
    decode_session_text_delta, decode_session_text_ended, decode_session_text_started,
    decode_session_tool_event,
};
use ghost_link_store::{
    ChatMode, ClaimedForm, FormCancelOutcome, FormInvalidation, FormOptionOutcome, FormTextOutcome,
    NewOutboxMessage, NewPendingAction, NewPendingForm, NewQueuedPrompt,
    PENDING_ACTION_KIND_BUSY_CHOICE, PENDING_ACTION_KIND_FORM_CHOICE,
    PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM, PENDING_ACTION_KIND_PERMISSION_CHOICE,
    PENDING_ACTION_KIND_STALE_MESSAGE, PendingAction, PendingForm, PendingFormField,
    PendingFormOption, PendingPermission, QueuedPrompt, RunRecord, Store, StoreError,
    TakePendingAction,
};
use ghost_link_tg::{InlineButton, TelegramClient, TelegramError};
use serde_json::Value;
use thiserror::Error;
use tokio::task::AbortHandle;
use uuid::Uuid;

use crate::format::{escape_html_text, utf16_len};
use crate::mirror::MirrorControl;
use crate::outbox::{
    OutboxWake, build_final_answer_messages, build_run_notice_messages, unix_ms_now,
};
use crate::pdf::{LocalPdfExtractor, PdfExtractor};
use crate::streaming::{DEFAULT_DRAFT_THROTTLE, DraftHandle};

/// Maximum number of characters Telegram accepts in one text message.
pub const TELEGRAM_MAX_MESSAGE_CHARS: usize = 4096;
/// Queue priority for ordinary Queue callbacks and FIFO ordering.
pub const QUEUE_PRIORITY: i64 = 0;
/// Queue priority for Interrupt-and-send callbacks (dispatched before normal queue entries).
pub const INTERRUPT_AND_SEND_PRIORITY: i64 = 1;
/// Label of the Queue inline button.
pub const QUEUE_BUTTON_TEXT: &str = "Queue";
/// Label of the Interrupt-and-send inline button.
pub const INTERRUPT_BUTTON_TEXT: &str = "Interrupt and send";
/// Filename used when a long assistant answer is delivered as a document.
pub const RESPONSE_DOCUMENT_FILENAME: &str = "ghostlink-response.md";
/// Caption attached to a long assistant answer delivered as a document.
pub const RESPONSE_DOCUMENT_CAPTION: &str =
    "Response is too long for a message; attached as a file.";
/// Telegram parse mode used for formatted assistant answer chunks and permission UI.
pub const FORMATTED_PARSE_MODE: &str = "HTML";
/// Maximum number of sessions queried per reconciliation pass when checking
/// open OpenCode permissions and forms.
pub const MAX_RECONCILE_CONFIRMATION_SESSIONS: usize = 64;
/// Safe HTML message budget in UTF-16 code units for permission descriptions.
pub const PERMISSION_SAFE_MESSAGE_UTF16_UNITS: usize = 3500;
/// Safe HTML message budget in UTF-16 code units for form descriptions.
pub const FORM_SAFE_MESSAGE_UTF16_UNITS: usize = 3500;
/// Safe HTML message budget in UTF-16 code units for stale-message confirmations.
pub const STALE_MESSAGE_SAFE_MESSAGE_UTF16_UNITS: usize = 3500;
/// Filename prefix for long stale-message documents.
pub const STALE_MESSAGE_DOCUMENT_PREFIX: &str = "stale-message-";
/// Caption for a long stale-message document.
pub const STALE_MESSAGE_DOCUMENT_CAPTION: &str =
    "The full stale message is attached. Choose Send anyway or Discard below.";
/// Short keyboard prompt after a long stale-message document.
pub const STALE_MESSAGE_DOCUMENT_PROMPT: &str =
    "The full stale message is attached above. Send it anyway?";
/// Label of the stale-message confirm button.
pub const STALE_MESSAGE_SEND_BUTTON_TEXT: &str = "Send anyway";
/// Label of the stale-message discard button.
pub const STALE_MESSAGE_DISCARD_BUTTON_TEXT: &str = "Discard";
/// Callback answer when a stale message is confirmed and dispatched.
pub const CALLBACK_STALE_CONFIRMED_REPLY: &str = "Sending the confirmed message.";
/// Callback answer when a stale message is discarded.
pub const CALLBACK_STALE_DISCARDED_REPLY: &str = "Stale message discarded.";
/// Chat notice when the full stale-message document could not be delivered.
pub const STALE_MESSAGE_DOCUMENT_FAILED_DISCARDED_NOTICE: &str =
    "Could not deliver the full stale message; it was discarded for safety.";
/// Chat notice when the stale-message confirmation keyboard could not be delivered.
pub const STALE_MESSAGE_DELIVERY_FAILED_DISCARDED_NOTICE: &str =
    "Could not show the stale message confirmation; it was discarded for safety.";
/// Chat notice when a stale-message confirmation expires.
pub const STALE_MESSAGE_EXPIRED_NOTICE: &str =
    "Stale message confirmation expired; the message was discarded.";
/// Label of the Once permission button.
pub const PERMISSION_ONCE_BUTTON_TEXT: &str = "Once";
/// Label of the Always permission button.
pub const PERMISSION_ALWAYS_BUTTON_TEXT: &str = "Always";
/// Label of the Deny permission button.
pub const PERMISSION_DENY_BUTTON_TEXT: &str = "Deny";
/// Label of the Confirm always button on the Always-rule preview.
pub const PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT: &str = "Confirm always";
/// Label of the Deny button on the Always-rule preview.
pub const PERMISSION_CONFIRM_DENY_BUTTON_TEXT: &str = "Deny";
/// Filename prefix for long permission request documents.
pub const PERMISSION_REQUEST_DOCUMENT_PREFIX: &str = "permission-request-";
/// Filename prefix for long Always-rule documents.
pub const PERMISSION_RULE_DOCUMENT_PREFIX: &str = "permission-rule-";
/// Caption for a long permission request document.
pub const PERMISSION_REQUEST_DOCUMENT_CAPTION: &str =
    "The full permission request is attached. Choose Once, Always, or Deny below.";
/// Caption for a long Always-rule document.
pub const PERMISSION_RULE_DOCUMENT_CAPTION: &str =
    "The full Always rule is attached. Confirm or deny below.";
/// Short button-message text after a long permission request document.
pub const PERMISSION_REQUEST_DOCUMENT_PROMPT: &str =
    "The full permission request is attached above. Choose an action:";
/// Short button-message text after a long Always-rule document.
pub const PERMISSION_RULE_DOCUMENT_PROMPT: &str =
    "The full Always rule is attached above. Confirm or deny:";
/// Callback answer when a permission request is allowed once.
pub const CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY: &str = "Allowed once.";
/// Callback answer when the Always-rule preview is opened.
pub const CALLBACK_PERMISSION_ALWAYS_CONFIRM_REPLY: &str =
    "Confirm whether to save this Always rule.";
/// Callback answer when the Always rule is saved.
pub const CALLBACK_PERMISSION_ALWAYS_ALLOWED_REPLY: &str = "Always rule allowed and saved.";
/// Callback answer when a permission request is denied.
pub const CALLBACK_PERMISSION_DENIED_REPLY: &str = "Denied.";
/// Callback answer when a permission decision could not be delivered to OpenCode.
pub const CALLBACK_PERMISSION_FAILED_REPLY: &str =
    "Could not deliver the permission decision to OpenCode.";
/// Callback answer when a long Always rule could not be delivered and was denied.
pub const CALLBACK_PERMISSION_DOCUMENT_FAILED_REPLY: &str =
    "Could not show the full Always rule; the permission request was denied.";
/// Chat notice when a permission request expires and is denied.
pub const PERMISSION_EXPIRED_NOTICE: &str = "Permission request expired and was denied.";
/// Chat notice when a full permission request document could not be delivered.
pub const PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE: &str =
    "Could not deliver the full permission request; it was denied for safety.";
/// Chat notice when a permission button message could not be delivered.
pub const PERMISSION_REQUEST_DELIVERY_FAILED_DENIED_NOTICE: &str =
    "Could not show the permission buttons; the permission request was denied for safety.";
/// Chat notice when a full Always-rule document could not be delivered.
pub const PERMISSION_RULE_DOCUMENT_FAILED_DENIED_NOTICE: &str =
    "Could not deliver the full Always rule; the permission request was denied for safety.";
/// Chat notice when an Always confirmation button message could not be delivered.
pub const PERMISSION_RULE_DELIVERY_FAILED_DENIED_NOTICE: &str =
    "Could not show the Always confirmation; the permission request was denied for safety.";

/// Label of the Cancel button shown on form prompts.
pub const FORM_CANCEL_BUTTON_TEXT: &str = "Cancel";
/// Cancellation message sent to OpenCode from the Telegram Cancel button.
pub const FORM_CANCEL_MESSAGE: &str = "Cancelled from Telegram";
/// Cancellation message sent to OpenCode when a form expires in Telegram.
pub const FORM_EXPIRED_CANCEL_MESSAGE: &str = "Form expired in Telegram";
/// Cancellation message sent to OpenCode after the initial form could not be delivered.
pub const FORM_DELIVERY_FAILED_CANCEL_MESSAGE: &str = "Form could not be shown in Telegram";
/// Cancellation message sent to OpenCode after a next-field prompt could not be delivered.
pub const FORM_NEXT_FIELD_FAILED_CANCEL_MESSAGE: &str =
    "Next form question could not be shown in Telegram";
/// Filename prefix for long form request documents.
pub const FORM_REQUEST_DOCUMENT_PREFIX: &str = "form-request-";
/// Caption for a long form request document.
pub const FORM_REQUEST_DOCUMENT_CAPTION: &str =
    "The full form is attached. Answer the current question below.";
/// Callback answer when a form option was recorded and the next field shown.
pub const CALLBACK_FORM_OPTION_RECORDED_REPLY: &str = "Answer recorded.";
/// Callback answer when the complete form answer was submitted.
pub const CALLBACK_FORM_SUBMITTED_REPLY: &str = "Answer submitted.";
/// Callback answer when the form answer could not be delivered to OpenCode.
pub const CALLBACK_FORM_SUBMIT_FAILED_REPLY: &str = "Could not submit the form answer to OpenCode.";
/// Callback answer when the form was cancelled and cancellation was delivered.
pub const CALLBACK_FORM_CANCELLED_REPLY: &str = "Form cancelled.";
/// Callback answer when the form was already settled in OpenCode.
pub const CALLBACK_FORM_ALREADY_SETTLED_REPLY: &str = "The form was already settled.";
/// Callback answer when local cancellation succeeded but OpenCode did not confirm it.
pub const CALLBACK_FORM_CANCEL_FAILED_REPLY: &str =
    "The form was closed locally, but OpenCode did not confirm the cancellation.";
/// Callback answer when the next field prompt could not be shown and the form was cancelled.
pub const CALLBACK_FORM_NEXT_FIELD_FAILED_REPLY: &str =
    "Could not show the next form question; the form was cancelled.";
/// Chat notice when the full form document could not be delivered.
pub const FORM_REQUEST_DOCUMENT_FAILED_CANCELLED_NOTICE: &str =
    "Could not deliver the full form; it was cancelled for safety.";
/// Chat notice when the form controls could not be delivered.
pub const FORM_REQUEST_CONTROLS_FAILED_CANCELLED_NOTICE: &str =
    "Could not show the form controls; the form was cancelled for safety.";
/// Chat notice when the next form field prompt could not be delivered.
pub const FORM_NEXT_FIELD_FAILED_CANCELLED_NOTICE: &str =
    "Could not show the next form question; the form was cancelled.";
/// Chat notice when a form expires and is cancelled.
pub const FORM_EXPIRED_NOTICE: &str = "Form request expired and was cancelled.";
/// Chat notice when a form expires but OpenCode did not confirm cancellation.
pub const FORM_EXPIRED_CANCEL_FAILED_NOTICE: &str =
    "Form request expired; OpenCode did not confirm the cancellation.";
/// Chat notice after a form answer is submitted successfully.
pub const FORM_ANSWER_SUBMITTED_NOTICE: &str = "Form answer submitted.";
/// Chat notice after a form answer submission fails (no retry).
pub const FORM_SUBMIT_FAILED_NOTICE: &str =
    "Could not submit the form answer to OpenCode. It was not retried automatically.";
/// Chat notice when a form was cancelled from Telegram.
pub const FORM_CANCELLED_NOTICE: &str = "Form cancelled.";
/// Chat notice when a form was already settled in OpenCode before cancellation.
pub const FORM_ALREADY_SETTLED_NOTICE: &str = "The form was already settled in OpenCode.";
/// Chat notice when local cancellation succeeded but OpenCode did not confirm it.
pub const FORM_CANCEL_FAILED_NOTICE: &str =
    "The form was closed locally, but OpenCode did not confirm the cancellation.";
/// Chat reminder when plain text is sent to an option-only form field.
pub const FORM_OPTION_ONLY_REMINDER: &str =
    "This question requires choosing an option button or Cancel. Reply with an option.";
/// Chat notice when reconciliation cleans a form interrupted during submission.
pub const FORM_SUBMITTING_RECONCILE_NOTICE: &str =
    "A form answer could not be confirmed after restart; it was not resubmitted automatically.";

/// Maximum number of recent root sessions requested by `/sessions`.
pub const SESSION_LIST_LIMIT: u32 = 10;
/// Maximum characters of an OpenCode session title shown in Telegram replies.
pub const SESSION_TITLE_MAX_CHARS: usize = 80;
/// Maximum number of session aliases rendered by `/aliases`.
pub const ALIAS_LIST_LIMIT: usize = 50;
/// Maximum characters in a bounded short session-ID label.
pub const SHORT_SESSION_ID_CHARS: usize = 8;
/// Label used in switch markers when no session is bound.
pub const SWITCH_MARKER_NONE_LABEL: &str = "none";
/// Prefix of the exact plain-text switch marker.
pub const SWITCH_MARKER_PREFIX: &str = "─── переключено на ";
/// Suffix of the exact plain-text switch marker.
pub const SWITCH_MARKER_SUFFIX: &str = " ───";
/// Maximum number of enabled chat models rendered by `/models`.
pub const MODEL_LIST_LIMIT: usize = 30;
/// Maximum characters of an OpenCode model display name shown in Telegram replies.
pub const MODEL_NAME_MAX_CHARS: usize = 80;
/// Heading prefix for the `/models` reply.
pub const MODELS_HEADER_PREFIX: &str = "Models for project ";
/// Reply prefix when no enabled chat models are available for the current project.
pub const NO_MODELS_PREFIX: &str = "No enabled chat models available for project ";
/// Reply when `/models` cannot load the model catalog from OpenCode.
pub const MODELS_ERROR_REPLY: &str = "Could not load models from OpenCode. Please try again later.";
/// Usage reply for `/model` without a valid single argument.
pub const MODEL_USAGE_REPLY: &str =
    "Usage: /model <provider/model[#variant]>. Use /models to list available models.";
/// Reply when `/model` receives a syntactically invalid argument.
pub const MODEL_INVALID_ARGUMENT_REPLY: &str =
    "Invalid model. Use /models to list available models.";
/// Reply when `/model` is requested without a current session mapping.
pub const MODEL_NO_SESSION_REPLY: &str =
    "No current session. Use /new or send a message to start a session first.";
/// Reply when `/model` is requested while the current session has an active run.
pub const MODEL_BLOCKED_ACTIVE_RUN_REPLY: &str =
    "A run is active for the current session. Cancel it with /cancel before changing the model.";
/// Reply when the current session cannot be found in OpenCode.
pub const MODEL_SESSION_NOT_FOUND_REPLY: &str =
    "The current session was not found in OpenCode. Use /new to start a new session.";
/// Reply when the current session cannot be loaded from OpenCode.
pub const MODEL_SESSION_FAILED_REPLY: &str =
    "Could not load the current session from OpenCode. Please try again later.";
/// Reply when the current session does not belong to the current trusted project.
pub const MODEL_WRONG_PROJECT_REPLY: &str = "The current session does not belong to the current project. Use /new to start a new session in this project.";
/// Reply when the requested model is disabled or absent from the current project catalog.
pub const MODEL_UNKNOWN_REPLY: &str =
    "That model is not available for the current project. Use /models to list available models.";
/// Reply when OpenCode rejects the model update.
pub const MODEL_SET_FAILED_REPLY: &str =
    "Could not change the model in OpenCode. It was not retried automatically.";
/// Reply prefix when a model is selected for the current session.
pub const MODEL_SELECTED_PREFIX: &str = "Model selected for the current session: ";
/// Usage reply for `/variant` without a valid single argument.
pub const VARIANT_USAGE_REPLY: &str =
    "Usage: /variant <name>. Use /variant default to reset the current model variant.";
/// Reply when `/variant` receives a syntactically invalid argument.
pub const VARIANT_INVALID_ARGUMENT_REPLY: &str =
    "Invalid variant. Use 1-64 letters, digits, '.', '_', or '-' characters.";
/// Reply when `/variant` is requested without a valid selected session model.
pub const VARIANT_NO_MODEL_REPLY: &str =
    "No model is selected for the current session. Use /model <provider/model> first.";
/// Reply when the selected session model is absent from the enabled project catalog.
pub const VARIANT_MODEL_UNAVAILABLE_REPLY: &str = "The current session model is not available for the current project. Use /model to select an available model.";
/// Reply when a named variant is requested for a model with no advertised variants.
pub const VARIANT_NONE_AVAILABLE_REPLY: &str =
    "The current model has no variants available. Use /variant default to reset.";
/// Prefix for the reply when a requested variant is not advertised by the model.
pub const VARIANT_UNKNOWN_PREFIX: &str =
    "That variant is not available for the current model. Available variants: ";
/// Suffix appended after the bounded list of available variants.
pub const VARIANT_UNKNOWN_SUFFIX: &str = " (use 'default' to reset).";
/// Reply when OpenCode rejects the model variant update.
pub const VARIANT_SET_FAILED_REPLY: &str =
    "Could not change the model variant in OpenCode. It was not retried automatically.";
/// Reply prefix when a model variant is selected for the current session.
pub const VARIANT_SELECTED_PREFIX: &str = "Variant selected for the current session: ";
/// Maximum number of advertised variant names listed in an error reply.
pub const MODEL_VARIANT_LIST_LIMIT: usize = 16;
/// Heading for the `/projects` reply.
pub const PROJECTS_HEADER: &str = "Trusted projects:";
/// Reply when no trusted projects are configured.
pub const NO_PROJECTS_REPLY: &str = "No trusted projects are configured.";
/// Reply when `/project` names a project not present in trusted configuration.
pub const PROJECT_UNKNOWN_REPLY: &str = "Unknown project. Use /projects to list trusted projects.";
/// Reply when `/project` receives a malformed or path-like argument.
pub const PROJECT_INVALID_ARGUMENT_REPLY: &str =
    "Invalid project name. Use /projects to list trusted projects.";
/// Usage reply for `/project` without a valid single argument.
pub const PROJECT_USAGE_REPLY: &str =
    "Usage: /project <name>. Use /projects to list trusted projects.";
/// Reply when `/project` is requested while the current session has an active run.
pub const PROJECT_BLOCKED_ACTIVE_RUN_REPLY: &str =
    "A run is active for the current session. Cancel it with /cancel before switching projects.";
/// Reply prefix when `/project` selects a different trusted project.
pub const PROJECT_SELECTED_PREFIX: &str = "Project selected: ";
/// Reply prefix when `/project` names the already selected project.
pub const PROJECT_ALREADY_SELECTED_PREFIX: &str = "Project already selected: ";
/// Reply when `/sessions` cannot list sessions from OpenCode.
pub const SESSIONS_ERROR_REPLY: &str =
    "Could not load sessions from OpenCode. Please try again later.";
/// Reply prefix when `/sessions` finds no sessions for the current project.
pub const NO_SESSIONS_PREFIX: &str = "No sessions found for project ";
/// Reply prefix when a session list is rendered.
pub const SESSIONS_HEADER_PREFIX: &str = "Sessions in project ";
/// Usage reply for `/alias` with missing or extra arguments.
pub const ALIAS_USAGE_REPLY: &str =
    "Usage: /alias <name> [session-id]. Use /aliases to list aliases.";
/// Reply when `/alias` receives an invalid alias or session ID.
pub const ALIAS_INVALID_ARGUMENT_REPLY: &str = "Invalid alias or session ID. Alias must be 1-32 lowercase letters, digits, '_' or '-', starting with a letter or digit.";
/// Reply when `/alias <name>` has no currently bound session.
pub const ALIAS_NO_SESSION_REPLY: &str = "No current session. Use /resume <alias|session-id> or /new first, or /alias <name> <session-id>.";
/// Reply when an alias target session does not exist in OpenCode.
pub const ALIAS_SESSION_NOT_FOUND_REPLY: &str =
    "That session was not found in OpenCode. Use /sessions to list sessions.";
/// Reply when an alias target session cannot be loaded from OpenCode.
pub const ALIAS_SESSION_FAILED_REPLY: &str =
    "Could not load that session from OpenCode. Please try again later.";
/// Reply when an alias target session belongs to another project or has no location.
pub const ALIAS_WRONG_PROJECT_REPLY: &str = "That session does not belong to the current project. Use /sessions to list sessions for this project.";
/// Reply when an alias target session is archived.
pub const ALIAS_SESSION_ARCHIVED_REPLY: &str =
    "That session is archived and unavailable. Choose another session.";
/// Static refusal for alias collisions or cross-project alias conflicts.
pub const ALIAS_CONFLICT_REPLY: &str = "That alias is already used in this chat or that session is already aliased in another project. Choose another alias.";
/// Static reply when saving an alias fails.
pub const ALIAS_STORE_FAILED_REPLY: &str = "Could not save the alias. Please try again later.";
/// Reply prefix when a new alias is saved.
pub const ALIAS_SET_PREFIX: &str = "Alias set: ";
/// Reply prefix when the requested alias is already assigned to that session.
pub const ALIAS_ALREADY_SET_PREFIX: &str = "Alias already set: ";
/// Reply prefix when a session's existing alias is replaced.
pub const ALIAS_UPDATED_PREFIX: &str = "Alias updated: ";
/// Failure reply for `/aliases`.
pub const ALIASES_ERROR_REPLY: &str = "Could not load session aliases. Please try again later.";
/// Empty reply for `/aliases`.
pub const ALIASES_EMPTY_REPLY: &str =
    "No session aliases in this chat. Use /alias <name> to create one.";
/// Heading for `/aliases`.
pub const ALIASES_HEADER: &str = "Session aliases:";
/// Usage reply for `/unalias` with missing or extra arguments.
pub const UNALIAS_USAGE_REPLY: &str = "Usage: /unalias <name>.";
/// Reply when `/unalias` receives an invalid alias.
pub const UNALIAS_INVALID_ARGUMENT_REPLY: &str = "Invalid alias. Use 1-32 lowercase letters, digits, '_' or '-', starting with a letter or digit.";
/// Reply prefix when an alias is removed.
pub const ALIAS_REMOVED_PREFIX: &str = "Alias removed: ";
/// Reply prefix when `/unalias` finds no matching alias.
pub const ALIAS_NOT_FOUND_PREFIX: &str = "Alias not found: ";
/// Failure reply when deleting an alias fails.
pub const UNALIAS_STORE_FAILED_REPLY: &str = "Could not remove the alias. Please try again later.";
/// Reply when `/resume` names an alias that belongs to another project.
pub const ALIAS_OTHER_PROJECT_REPLY: &str = "That alias belongs to another project. Use /aliases to list aliases or /project to switch projects.";
/// Failure reply when resolving an alias during `/resume` fails.
pub const RESUME_ALIAS_STORE_FAILED_REPLY: &str =
    "Could not resolve session aliases. Please try again later.";
/// Reply when `/resume` target session is archived.
pub const RESUME_SESSION_ARCHIVED_REPLY: &str =
    "That session is archived and unavailable. Choose another session.";
/// Usage reply for `/resume` without a valid single argument.
pub const RESUME_USAGE_REPLY: &str =
    "Usage: /resume <alias|session-id>. Use /sessions to list sessions.";
/// Reply when `/resume` receives an invalid session ID.
pub const RESUME_INVALID_ARGUMENT_REPLY: &str =
    "Invalid session ID. Use /sessions to list sessions.";
/// Reply when `/resume` is requested while the current session has an active run.
pub const RESUME_BLOCKED_ACTIVE_RUN_REPLY: &str = "A run is active for the current session. Cancel it with /cancel before resuming another session.";
/// Reply when `/resume` target does not exist in OpenCode.
pub const RESUME_SESSION_NOT_FOUND_REPLY: &str =
    "That session was not found in OpenCode. Use /sessions to list sessions.";
/// Reply when `/resume` cannot load the target session.
pub const RESUME_SESSION_FAILED_REPLY: &str =
    "Could not load that session from OpenCode. Please try again later.";
/// Reply when `/resume` target belongs to a different project or has no location.
pub const RESUME_WRONG_PROJECT_REPLY: &str = "That session does not belong to the current project. Use /sessions to list sessions for this project.";
/// Reply when `/resume` target currently has an active run in OpenCode.
pub const RESUME_SESSION_ACTIVE_REPLY: &str =
    "That session has an active run in OpenCode. Wait for it to finish or cancel it first.";
/// Reply when `/resume` cannot verify whether the target session is idle.
pub const RESUME_ACTIVE_CHECK_FAILED_REPLY: &str =
    "Could not verify whether that session is idle in OpenCode. Please try again later.";
/// Reply prefix when a session is resumed.
pub const RESUMED_SESSION_PREFIX: &str = "Resumed session ";
/// Reply for an unknown slash command.
pub const UNKNOWN_COMMAND_REPLY: &str = "Unknown command. Use /help to see available commands.";
/// Reply when a no-argument command receives extra tokens.
pub const UNEXPECTED_ARGUMENTS_REPLY: &str =
    "This command does not take arguments. Use /help to see available commands.";
/// Usage reply for `/mode` with extra tokens.
pub const MODE_USAGE_REPLY: &str =
    "Usage: /mode [pult|bridge]. Use /mode to show the current mode.";
/// Reply when `/mode` receives an unsupported argument.
pub const MODE_INVALID_ARGUMENT_REPLY: &str = "Invalid mode. Use /mode pult or /mode bridge.";
/// Static guidance when bridge-mode input arrives without a bound session.
pub const BRIDGE_NO_SESSION_REPLY: &str = "No session is bound in bridge mode. Use /resume <alias|session-id> or /new to bind a session first.";
/// Separate final line appended transiently to Telegram-originated bridge prompts.
///
/// The marker is plain text (no Markdown or ANSI) and is never persisted in
/// SQLite, never parsed as a command, and never logged with prompt content.
pub const TELEGRAM_ORIGIN_MARKER: &str = "└─ Отправлено из Telegram";

/// Live reverse-mirror state shown by `/status` and `/help`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MirrorState {
    /// Reverse mirroring is disabled (pult mode or bridge without a bound session).
    Disabled,
    /// Bridge mode has a bound session available for reverse mirroring.
    Active,
    /// Bridge mode's bound session is unavailable; mirroring is paused until an
    /// explicit successful `/resume`, `/new`, or `/mode` change.
    Paused,
}

impl MirrorState {
    /// Complete `/status` and `/help` line.
    pub const fn status_line(self) -> &'static str {
        match self {
            Self::Disabled => "Mirror: disabled",
            Self::Active => "Mirror: active",
            Self::Paused => "Mirror: paused: session unavailable",
        }
    }
}

/// Static greeting for `/start`.
pub const START_REPLY: &str = "GhostLink is running. Use /help to see available commands.";
/// Static help text for `/help` (mode/bound context is appended per chat).
pub const HELP_REPLY: &str = "/start — show greeting\n/help — show this help\n/mode [pult|bridge] — show or switch the chat mode (default pult)\n/projects — list trusted projects\n/project <name> — select a trusted project\n/new — start a new OpenCode session in the current project\n/sessions — list sessions in the current project\n/resume <alias|session-id> — resume a session from the current project\n/alias <name> — assign an alias to the current session\n/alias <name> <session-id> — assign an alias to a session in the current project\n/aliases — list session aliases for this chat\n/unalias <name> — remove a session alias\n/models — list available chat models for the current project\n/model <provider/model[#variant]> — set the model and optional variant for the current session\n/variant <name> — select a variant for the current model (default resets)\n/status — show GhostLink status\n/cancel — interrupt the active run (/stop alias)\nSend any text, a JPEG/PNG/WebP image or bounded image album (up to 10 MiB per image, 30 MiB total), a single PDF document (up to 10 MiB; caption becomes the prompt), or a voice message (Ogg/Opus, up to 10 MiB, 1-300 seconds; requires opt-in transcription) to prompt the current session. Media messages do not answer forms; send text for free-text form answers or use option buttons or Cancel on form questions. In pult mode a missing session is created automatically; in bridge mode bind a session with /resume or /new before sending messages. In bridge mode, new user text/images from the bound session are mirrored to Telegram with a signature; assistant messages and Telegram-originated messages are not mirrored. Final answers and notices for Telegram-originated runs are delivered through the durable outbox.";
/// Confirmation after `/new` creates and stores a session.
pub const NEW_SESSION_REPLY: &str = "New OpenCode session created.";
/// Reply when `/new` is requested while the current session has an active run.
pub const NEW_BLOCKED_ACTIVE_RUN_REPLY: &str =
    "A run is active for the current session. Wait for it to finish before starting a new session.";
/// Reply when session creation fails because OpenCode is unavailable or rejects it.
pub const NEW_SESSION_FAILED_REPLY: &str =
    "OpenCode is unavailable right now; the session was not created. Please try again later.";
/// Reply when a session must be created before sending a prompt and creation fails.
pub const PROMPT_SESSION_FAILED_REPLY: &str =
    "OpenCode is unavailable right now; the prompt was not sent. Please try again later.";
/// Reply when the prompt API call fails. The prompt is never retried automatically.
pub const PROMPT_FAILED_REPLY: &str = "Could not send the prompt to OpenCode. It was not retried automatically; send a new message to try again.";
/// Prompt-plus-buttons text sent when a prompt arrives during an active run.
pub const BUSY_SESSION_REPLY: &str = "A run is already active. How should I handle your message?";
/// Callback answer when a prompt was queued behind the active run.
pub const CALLBACK_QUEUED_REPLY: &str = "Queued.";
/// Callback answer when a callback key is unknown, used, expired, or not bound to this user/chat.
pub const CALLBACK_UNAVAILABLE_REPLY: &str = "This action is no longer available.";
/// Callback answer when an interrupt request was accepted for the active run.
pub const CALLBACK_INTERRUPTING_REPLY: &str =
    "Interrupting the current run; your message will be sent next.";
/// Callback answer when the interrupt request failed but the prompt was queued.
pub const CALLBACK_INTERRUPT_FAILED_REPLY: &str =
    "Could not interrupt the current run; your message is queued.";
/// Callback answer when Interrupt-and-send finds no active run and starts the prompt immediately.
pub const CALLBACK_INTERRUPT_IDLE_REPLY: &str =
    "The run already finished; sending your message now.";
/// Reply when `/cancel` or `/stop` finds no active run.
pub const CANCEL_NO_ACTIVE_REPLY: &str = "There is no active run to cancel.";
/// Reply when `/cancel` or `/stop` successfully requested an interrupt and cleared the queue.
pub const CANCEL_REQUESTED_REPLY: &str =
    "Cancellation requested. Queued messages for this session were cleared.";
/// Reply when `/cancel` or `/stop` could not request an interrupt.
pub const CANCEL_FAILED_REPLY: &str =
    "Could not interrupt the active run. It is still running; please try again.";
/// Notice when the native draft Stop button could not interrupt the active run.
///
/// The stop action is never retried automatically; the run and queue remain
/// unchanged, and the user can still use `/cancel` explicitly.
pub const STOP_FAILED_NOTICE: &str =
    "Could not stop the active run. It is still running; use /cancel to try again.";
/// Reply when an admitted message has no usable text payload.
pub const ONLY_TEXT_SUPPORTED_REPLY: &str = "Only text prompts are supported.";
/// Static refusal for unsupported or malformed media attachments.
pub const ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY: &str =
    "Only text, images (JPEG, PNG, WebP), PDF documents, and voice messages are supported.";
/// Static refusal when voice messages are used without configured transcription.
pub const VOICE_NOT_ENABLED_REPLY: &str = "Voice messages are not enabled.";
/// Static refusal when the configured transcription model is unavailable.
pub const VOICE_NOT_AVAILABLE_REPLY: &str = "Voice transcription is not available right now.";
/// Static refusal when a voice message exceeds the size limit.
pub const VOICE_TOO_LARGE_REPLY: &str =
    "The voice message is too large. The maximum size is 10 MiB.";
/// Static notice when Telegram's voice file lookup or download fails.
pub const VOICE_DOWNLOAD_FAILED_REPLY: &str =
    "Could not download the voice message from Telegram. It was not sent to OpenCode.";
/// Static refusal when downloaded voice bytes fail Ogg/Opus magic validation.
pub const VOICE_INVALID_REPLY: &str = "The voice message could not be verified as a valid Ogg/Opus audio file. It was not sent to OpenCode.";
/// Static refusal when experimental voice transcription fails or is unusable.
pub const VOICE_TRANSCRIPTION_FAILED_REPLY: &str =
    "Could not transcribe the voice message. It was not sent to OpenCode.";
/// Static refusal when an image exceeds the size limit.
pub const IMAGE_TOO_LARGE_REPLY: &str = "Image is too large. The maximum size is 10 MiB.";
/// Static refusal when a PDF document exceeds the size limit.
pub const PDF_TOO_LARGE_REPLY: &str = "The PDF document is too large. The maximum size is 10 MiB.";
/// Static notice when Telegram's PDF file lookup or download fails.
pub const PDF_DOWNLOAD_FAILED_REPLY: &str =
    "Could not download the PDF document from Telegram. It was not sent to OpenCode.";
/// Static refusal when downloaded PDF bytes fail magic validation.
pub const PDF_INVALID_REPLY: &str =
    "The PDF document could not be verified as a valid PDF file. It was not sent to OpenCode.";
/// Static refusal when local PDF text extraction fails or yields no text.
pub const PDF_EXTRACTION_FAILED_REPLY: &str =
    "Could not extract readable text from the PDF document. It was not sent to OpenCode.";
/// Static refusal when an album exceeds the per-image or total size limit.
pub const ALBUM_TOO_LARGE_REPLY: &str =
    "The album is too large. Each image must be at most 10 MiB and the total at most 30 MiB.";
/// Static refusal when an album contains more than the maximum item count.
pub const ALBUM_TOO_MANY_IMAGES_REPLY: &str = "An album can contain at most 10 images.";
/// Static notice when Telegram's file lookup or download fails.
pub const IMAGE_DOWNLOAD_FAILED_REPLY: &str =
    "Could not download the image from Telegram. It was not sent to OpenCode.";
/// Static refusal when downloaded bytes fail MIME/magic validation.
pub const IMAGE_INVALID_REPLY: &str = "The image could not be verified as a supported JPEG, PNG, or WebP file. It was not sent to OpenCode.";
/// Prompt text used when an image has no caption.
pub const IMAGE_PROMPT_FALLBACK_TEXT: &str = "Please analyze the attached image.";
/// Prompt text used when no item of an album has a caption.
pub const ALBUM_PROMPT_FALLBACK_TEXT: &str = "Please analyze the attached images.";
/// Prompt text used when a PDF document has no caption.
pub const PDF_PROMPT_FALLBACK_TEXT: &str = "Please analyze the attached PDF document.";
/// Fixed delimiter opening the transient extracted PDF text section.
pub const PDF_TEXT_BEGIN_DELIMITER: &str = "----- BEGIN EXTRACTED PDF TEXT -----";
/// Fixed delimiter closing the transient extracted PDF text section.
pub const PDF_TEXT_END_DELIMITER: &str = "----- END EXTRACTED PDF TEXT -----";
/// Placeholder shown in stale confirmations for captionless images.
pub const STALE_IMAGE_PLACEHOLDER: &str = "(image attachment)";
/// Placeholder shown in stale confirmations for captionless PDF documents.
pub const STALE_PDF_PLACEHOLDER: &str = "(PDF document)";
/// Placeholder shown in stale confirmations for captionless voice messages.
pub const STALE_VOICE_PLACEHOLDER: &str = "(voice message)";
/// Metadata line prefix shown in stale image confirmations.
pub const STALE_IMAGE_METADATA_PREFIX: &str = "Image: ";
/// Metadata line prefix shown in stale PDF confirmations.
pub const STALE_PDF_METADATA_PREFIX: &str = "PDF: ";
/// Metadata line prefix shown in stale voice confirmations.
pub const STALE_VOICE_METADATA_PREFIX: &str = "Voice: ";
/// Metadata block prefix shown in stale album confirmations.
pub const STALE_ALBUM_METADATA_PREFIX: &str = "Images:";
/// Notice sent when a run fails.
pub const RUN_FAILED_NOTICE: &str = "The OpenCode run failed.";
/// Notice sent when a run is interrupted or aborted.
pub const RUN_ABORTED_NOTICE: &str = "The OpenCode run was interrupted.";
/// Notice sent when OpenCode reports success but returns no assistant text.
pub const RUN_NO_ANSWER_NOTICE: &str = "The run finished without a text answer.";
/// Notice sent when reconciliation finds a run that is no longer active without a
/// final answer (for example after an OpenCode crash or restart).
pub const RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE: &str =
    "The run ended without a final answer. It was not retried automatically.";
/// Notice sent when a final answer outbox delivery fails permanently.
pub const FINAL_ANSWER_DELIVERY_FAILED_NOTICE: &str = "The final answer could not be delivered permanently. The prompt was not retried automatically.";

/// Static failure classification for alias target validation.
enum AliasTargetError {
    /// OpenCode returned 404 for the target session.
    NotFound,
    /// OpenCode lookup failed with another error.
    Failed,
    /// Target session is archived.
    Archived,
    /// Target session has no location or a mismatched exact project location.
    WrongProject,
}

impl AliasTargetError {
    fn static_reply(self) -> &'static str {
        match self {
            Self::NotFound => ALIAS_SESSION_NOT_FOUND_REPLY,
            Self::Failed => ALIAS_SESSION_FAILED_REPLY,
            Self::Archived => ALIAS_SESSION_ARCHIVED_REPLY,
            Self::WrongProject => ALIAS_WRONG_PROJECT_REPLY,
        }
    }
}

/// Error from dialogue handling that must propagate to the polling loop.
#[derive(Debug, Error)]
pub enum RuntimeError {
    /// SQLite persistence failure.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// Telegram transport or API failure.
    #[error(transparent)]
    Telegram(#[from] TelegramError),
}

/// Outcome inferred from a session's newest turn messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RunOutcome {
    /// Execution succeeded; carries the final assistant text when present.
    Succeeded(Option<String>),
    /// Execution failed.
    Failed,
    /// Execution was interrupted or aborted.
    Aborted,
    /// The backend is no longer active but no terminal outcome was recorded
    /// (for example a partial assistant message left by a crash).
    Incomplete,
}

/// Enum describing the result of an attempted queued-prompt start.
enum QueuedStart {
    /// A queued prompt was atomically claimed and its run created.
    Started(RunRecord, Box<QueuedPrompt>),
    /// No action is needed (active run exists, queue is empty, or another
    /// starter/cancellation is already in progress).
    Skipped,
}

/// Downloaded, validated image bytes ready for one transient prompt request.
struct PreparedImage {
    mime: ImageMime,
    bytes: Vec<u8>,
}

/// Downloaded, validated media bytes ready for one transient prompt request.
struct PreparedMedia {
    images: Vec<PreparedImage>,
    is_album: bool,
}

/// Outcome of resolving media attachments before dispatch.
enum MediaPreparation {
    /// Download and magic validation succeeded for every item.
    Ready(PreparedMedia),
    /// Static safe refusal to send to the owner.
    Refused(&'static str),
}

/// Extracted transient PDF text ready for one prompt request.
struct PreparedPdf {
    text: String,
    chars: usize,
    truncated: bool,
    bytes: usize,
}

/// Safe PDF prompt log fields (no content or identifiers).
#[derive(Clone, Copy)]
struct PdfPromptLog {
    bytes: usize,
    chars: usize,
    truncated: bool,
}

/// Outcome of resolving one PDF attachment before dispatch.
enum PdfPreparation {
    /// Download, magic validation, and bounded extraction succeeded.
    Ready(PreparedPdf),
    /// Static safe refusal to send to the owner.
    Refused(&'static str),
}

/// Downloaded, validated voice bytes ready for one transient transcription call.
struct PreparedVoiceAudio {
    bytes: Vec<u8>,
}

/// Transient transcript ready for one prompt request (never persisted or logged).
struct PreparedVoice {
    transcript: String,
    bytes: usize,
    duration_secs: u32,
    chars: usize,
}

/// Safe voice prompt log fields (no content or identifiers).
#[derive(Clone, Copy)]
struct VoicePromptLog {
    bytes: usize,
    duration_secs: u32,
    chars: usize,
}

/// Outcome of resolving one voice attachment before transcription.
enum VoiceAudioPreparation {
    /// Download and Ogg/Opus magic validation succeeded.
    Ready(PreparedVoiceAudio),
    /// Static safe refusal to send to the owner.
    Refused(&'static str),
}

/// Stale media metadata carried into confirmation rendering and persistence.
enum StaleMedia {
    /// A single image or a bounded image album.
    Images {
        attachments: Vec<ImageAttachment>,
        is_album: bool,
    },
    /// A single PDF document.
    Pdf(PdfAttachment),
    /// A single voice message.
    Voice(VoiceAttachment),
}

/// Snapshot read atomically from the store for `/status`.
type StatusSnapshot = (
    ChatMode,
    Option<String>,
    Option<String>,
    Option<RunStatus>,
    usize,
    usize,
);

/// Shared dialogue state used by the Telegram poller and event loop.
pub struct Dialogue {
    telegram: Arc<TelegramClient>,
    opencode: Arc<OpencodeClient>,
    store: Arc<Mutex<Store>>,
    projects: BTreeMap<String, PathBuf>,
    confirmation_ttl_secs: i64,
    stale_message_secs: u64,
    clock: Arc<dyn Fn() -> i64 + Send + Sync>,
    in_flight_prompts: Mutex<HashSet<String>>,
    queue_start_lock: Mutex<()>,
    canceling_sessions: Mutex<HashSet<String>>,
    finalizing_runs: Mutex<HashSet<i64>>,
    native_stop_runs: Mutex<HashSet<i64>>,
    suppressed_draft_runs: Mutex<HashSet<i64>>,
    expiry_tasks: Mutex<HashMap<String, AbortHandle>>,
    draft_throttle: Duration,
    draft_streams: Mutex<HashMap<i64, DraftHandle>>,
    outbox_wake: Arc<OutboxWake>,
    pdf_extractor: Arc<dyn PdfExtractor>,
    voice_transcription_model: Option<ModelRef>,
    mirror_control: MirrorControl,
    #[cfg(test)]
    auto_drain_outbox: bool,
}

impl Dialogue {
    /// Creates dialogue state around the shared adapters and store.
    ///
    /// `projects` is the trusted configuration map of project names to
    /// absolute directories. Only these names can be selected and only their
    /// paths are ever passed to OpenCode. `confirmation_ttl_secs` is the
    /// lifetime of busy-session pending actions (and confirmations).
    pub fn new(
        telegram: Arc<TelegramClient>,
        opencode: Arc<OpencodeClient>,
        store: Arc<Mutex<Store>>,
        projects: BTreeMap<String, PathBuf>,
        confirmation_ttl_secs: u64,
    ) -> Self {
        Self {
            telegram,
            opencode,
            store,
            projects,
            confirmation_ttl_secs: i64::try_from(confirmation_ttl_secs).unwrap_or(i64::MAX),
            stale_message_secs: crate::config::DEFAULT_STALE_MESSAGE_SECS,
            clock: Arc::new(system_unix_now),
            in_flight_prompts: Mutex::new(HashSet::new()),
            queue_start_lock: Mutex::new(()),
            canceling_sessions: Mutex::new(HashSet::new()),
            finalizing_runs: Mutex::new(HashSet::new()),
            native_stop_runs: Mutex::new(HashSet::new()),
            suppressed_draft_runs: Mutex::new(HashSet::new()),
            expiry_tasks: Mutex::new(HashMap::new()),
            draft_throttle: DEFAULT_DRAFT_THROTTLE,
            draft_streams: Mutex::new(HashMap::new()),
            outbox_wake: OutboxWake::new(),
            pdf_extractor: Arc::new(LocalPdfExtractor::new()),
            voice_transcription_model: None,
            mirror_control: MirrorControl::new(),
            #[cfg(test)]
            auto_drain_outbox: true,
        }
    }

    /// Shares the live mirror state/control handle with the reverse-mirror worker.
    pub fn with_mirror_control(mut self, mirror_control: MirrorControl) -> Self {
        self.mirror_control = mirror_control;
        self
    }

    /// Overrides the PDF text extractor (used by deterministic tests).
    #[cfg(test)]
    pub(crate) fn with_pdf_extractor(mut self, extractor: Arc<dyn PdfExtractor>) -> Self {
        self.pdf_extractor = extractor;
        self
    }

    /// Enables voice transcription with a configured `provider/model` reference.
    ///
    /// `None` (the default) disables voice messages. Invalid references are
    /// treated as disabled; production configuration validates the value
    /// fail-fast before constructing the dialogue.
    pub fn with_voice_transcription_model(mut self, model: Option<&str>) -> Self {
        self.voice_transcription_model = model.and_then(|value| {
            let (provider_id, model_id) = split_model_arg(value)?;
            Some(ModelRef {
                id: model_id.to_owned(),
                provider_id: provider_id.to_owned(),
                variant: None,
            })
        });
        self
    }

    /// Overrides the age threshold after which a Telegram message is treated as
    /// stale and requires explicit confirmation before execution.
    pub fn with_stale_message_secs(mut self, stale_message_secs: u64) -> Self {
        self.stale_message_secs = stale_message_secs;
        self
    }

    /// Overrides the dialogue clock (used by deterministic tests).
    #[cfg(test)]
    pub(crate) fn with_clock(mut self, clock: Arc<dyn Fn() -> i64 + Send + Sync>) -> Self {
        self.clock = clock;
        self
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    /// Disables the test-only automatic outbox drain so a test can exercise
    /// asynchronous delivery, retries, restart recovery, and a background
    /// worker explicitly.
    #[cfg(test)]
    pub(crate) fn with_manual_outbox(mut self) -> Self {
        self.auto_drain_outbox = false;
        self
    }

    #[cfg(test)]
    async fn auto_drain_outbox(self: &Arc<Self>) {
        if !self.auto_drain_outbox {
            return;
        }
        let worker = crate::outbox::OutboxWorker::new(Arc::clone(self)).with_fixed_jitter(0.5);
        loop {
            match worker.process_due_at(unix_ms_now()).await {
                Ok(report) if report.claimed > 0 => continue,
                Ok(_) => break,
                Err(error) => {
                    tracing::warn!(error = %error, "test outbox auto-drain failed");
                    break;
                }
            }
        }
    }

    pub(crate) fn telegram(&self) -> &Arc<TelegramClient> {
        &self.telegram
    }

    pub(crate) fn outbox_wake(&self) -> &Arc<OutboxWake> {
        &self.outbox_wake
    }

    /// Overrides the minimum interval between streaming draft updates.
    ///
    /// Production uses [`DEFAULT_DRAFT_THROTTLE`] (one second); tests use short
    /// or long intervals to keep timing deterministic and fast.
    #[cfg(test)]
    pub fn with_streaming_throttle(mut self, throttle: Duration) -> Self {
        self.draft_throttle = throttle;
        self
    }

    pub(crate) fn opencode(&self) -> &Arc<OpencodeClient> {
        &self.opencode
    }

    pub(crate) fn store(&self) -> &Arc<Mutex<Store>> {
        &self.store
    }

    /// Handles one admitted Telegram update, sending any immediate reply.
    ///
    /// Commands and plain text are processed in order on the poller task. A
    /// successful prompt call produces no immediate reply; the final answer is
    /// delivered by the SSE/reconciliation path.
    pub async fn handle_update(
        self: &Arc<Self>,
        accepted: &AcceptedUpdate,
    ) -> Result<(), RuntimeError> {
        let now = self.now();
        let result = if is_message_stale(accepted.message_date(), now, self.stale_message_secs) {
            self.handle_stale_message(accepted, now).await
        } else {
            self.handle_fresh_update(accepted).await
        };
        #[cfg(test)]
        self.auto_drain_outbox().await;
        result
    }

    async fn handle_fresh_update(
        self: &Arc<Self>,
        accepted: &AcceptedUpdate,
    ) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        match accepted.command_parse() {
            CommandParse::Command(Command::Start) => self.reply(chat_id, START_REPLY).await,
            CommandParse::Command(Command::Help) => self.handle_help(chat_id).await,
            CommandParse::Command(Command::Mode(mode)) => self.handle_mode(chat_id, mode).await,
            CommandParse::Command(Command::New) => self.handle_new(chat_id).await,
            CommandParse::Command(Command::Projects) => self.handle_projects(chat_id).await,
            CommandParse::Command(Command::Project(name)) => {
                self.handle_project(chat_id, &name).await
            }
            CommandParse::Command(Command::Status) => self.handle_status(chat_id).await,
            CommandParse::Command(Command::Sessions) => self.handle_sessions(chat_id).await,
            CommandParse::Command(Command::Resume(session_id)) => {
                self.handle_resume(chat_id, &session_id).await
            }
            CommandParse::Command(Command::Alias(name, target)) => {
                self.handle_alias(chat_id, &name, target.as_deref()).await
            }
            CommandParse::Command(Command::Aliases) => self.handle_aliases(chat_id).await,
            CommandParse::Command(Command::Unalias(name)) => {
                self.handle_unalias(chat_id, &name).await
            }
            CommandParse::Command(Command::Models) => self.handle_models(chat_id).await,
            CommandParse::Command(Command::Model(reference)) => {
                self.handle_model(chat_id, &reference).await
            }
            CommandParse::Command(Command::Variant(name)) => {
                self.handle_variant(chat_id, &name).await
            }
            CommandParse::Command(Command::Cancel) => self.handle_cancel(chat_id).await,
            CommandParse::Invalid(error) => self.reply(chat_id, command_error_reply(error)).await,
            CommandParse::PlainText => self.handle_plain_text(accepted).await,
        }
    }

    async fn handle_stale_message(
        self: &Arc<Self>,
        accepted: &AcceptedUpdate,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        let from_id = accepted.from_id();
        let media: Option<StaleMedia> = match accepted.attachment() {
            Some(MessageAttachment::Unsupported) => {
                tracing::info!(chat_id, "stale unsupported media attachment refused");
                return self
                    .reply(chat_id, ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY)
                    .await;
            }
            Some(MessageAttachment::Image(attachment)) => Some(StaleMedia::Images {
                attachments: vec![attachment.clone()],
                is_album: false,
            }),
            Some(MessageAttachment::Pdf(attachment)) => {
                if let Some(reply) = pdf_metadata_refusal(attachment) {
                    tracing::info!(chat_id, "stale pdf metadata refused without confirmation");
                    return self.reply(chat_id, reply).await;
                }
                Some(StaleMedia::Pdf(attachment.clone()))
            }
            Some(MessageAttachment::Voice(attachment)) => {
                if self.voice_transcription_model.is_none() {
                    tracing::info!(chat_id, "stale voice refused: voice not enabled");
                    return self.reply(chat_id, VOICE_NOT_ENABLED_REPLY).await;
                }
                if let Some(reply) = voice_metadata_refusal(attachment) {
                    tracing::info!(chat_id, "stale voice metadata refused without confirmation");
                    return self.reply(chat_id, reply).await;
                }
                Some(StaleMedia::Voice(attachment.clone()))
            }
            Some(MessageAttachment::Album(attachments)) => {
                if let Some(reply) = media_metadata_refusal(attachments, true) {
                    tracing::info!(
                        chat_id,
                        images = attachments.len(),
                        "stale album metadata refused without confirmation"
                    );
                    return self.reply(chat_id, reply).await;
                }
                Some(StaleMedia::Images {
                    attachments: attachments.clone(),
                    is_album: true,
                })
            }
            None => None,
        };
        let text = accepted.text().filter(|text| !text.trim().is_empty());
        if media.is_none() && text.is_none() {
            tracing::info!(
                chat_id,
                "stale message has no usable text; rejected without confirmation"
            );
            return self.reply(chat_id, ONLY_TEXT_SUPPORTED_REPLY).await;
        }
        let key = Uuid::new_v4().simple().to_string();
        let (
            prompt_text,
            html,
            full_document_text,
            image_stale,
            album_stale,
            pdf_stale,
            voice_stale,
        ) = match media.as_ref() {
            Some(StaleMedia::Images {
                attachments,
                is_album: true,
            }) => {
                let metadata = render_album_metadata_summary(attachments);
                let body = text
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("(image album, {} images)", attachments.len()));
                let html =
                    render_stale_album_confirmation(&body, &metadata, self.stale_message_secs);
                let full = format!("{body}\n\n{STALE_ALBUM_METADATA_PREFIX}\n{metadata}\n");
                (
                    text.unwrap_or("").to_owned(),
                    html,
                    full,
                    true,
                    true,
                    false,
                    false,
                )
            }
            Some(StaleMedia::Images {
                attachments,
                is_album: false,
            }) => {
                let attachment = attachments
                    .first()
                    .expect("single image metadata must contain one item");
                let metadata = attachment.metadata_summary();
                let body = text.unwrap_or(STALE_IMAGE_PLACEHOLDER);
                let html =
                    render_stale_image_confirmation(body, &metadata, self.stale_message_secs);
                let full = format!("{body}\n\n{STALE_IMAGE_METADATA_PREFIX}{metadata}\n");
                (
                    text.unwrap_or("").to_owned(),
                    html,
                    full,
                    true,
                    false,
                    false,
                    false,
                )
            }
            Some(StaleMedia::Pdf(attachment)) => {
                let metadata = attachment.metadata_summary();
                let body = text.unwrap_or(STALE_PDF_PLACEHOLDER);
                let html = render_stale_pdf_confirmation(body, &metadata, self.stale_message_secs);
                let full = format!("{body}\n\n{STALE_PDF_METADATA_PREFIX}{metadata}\n");
                (
                    text.unwrap_or("").to_owned(),
                    html,
                    full,
                    false,
                    false,
                    true,
                    false,
                )
            }
            Some(StaleMedia::Voice(attachment)) => {
                let metadata = attachment.metadata_summary();
                let body = text.unwrap_or(STALE_VOICE_PLACEHOLDER);
                let html =
                    render_stale_voice_confirmation(body, &metadata, self.stale_message_secs);
                let full = format!("{body}\n\n{STALE_VOICE_METADATA_PREFIX}{metadata}\n");
                (
                    text.unwrap_or("").to_owned(),
                    html,
                    full,
                    false,
                    false,
                    false,
                    true,
                )
            }
            None => {
                let text = text.expect("text presence checked above");
                let html = render_stale_message_confirmation(text, self.stale_message_secs);
                (
                    text.to_owned(),
                    html,
                    text.to_owned(),
                    false,
                    false,
                    false,
                    false,
                )
            }
        };
        let stored_attachments = match media.as_ref() {
            Some(StaleMedia::Images { attachments, .. }) => stored_media_attachments(attachments),
            Some(StaleMedia::Pdf(attachment)) => {
                vec![MediaAttachment::Pdf(attachment.clone())]
            }
            Some(StaleMedia::Voice(attachment)) => {
                vec![MediaAttachment::Voice(attachment.clone())]
            }
            None => Vec::new(),
        };
        let long = utf16_len(&html) > STALE_MESSAGE_SAFE_MESSAGE_UTF16_UNITS;
        if long {
            let filename = format!("{STALE_MESSAGE_DOCUMENT_PREFIX}{}.txt", &key[..12]);
            if let Err(error) = self
                .telegram
                .send_document(
                    chat_id,
                    &filename,
                    full_document_text.as_bytes(),
                    Some(STALE_MESSAGE_DOCUMENT_CAPTION),
                    None,
                )
                .await
            {
                tracing::warn!(
                    chat_id,
                    error_kind = telegram_error_kind(&error),
                    "failed to deliver full stale message document; discarding fail-closed"
                );
                self.send_notice_best_effort(
                    chat_id,
                    STALE_MESSAGE_DOCUMENT_FAILED_DISCARDED_NOTICE,
                )
                .await;
                return Ok(());
            }
        }
        let pending = NewPendingAction {
            key: key.clone(),
            kind: PENDING_ACTION_KIND_STALE_MESSAGE.to_owned(),
            chat_id,
            from_id,
            session_id: None,
            prompt_text,
            message_id: None,
            permission: None,
            form_id: None,
            attachments: stored_attachments,
            created_at: now,
            expires_at: now.saturating_add(self.confirmation_ttl_secs),
        };
        let created = { lock_store(&self.store).create_pending_action(&pending)? };
        let confirm_data = stale_callback_data(CallbackAction::StaleMessageConfirm, &key)?;
        let discard_data = stale_callback_data(CallbackAction::StaleMessageDiscard, &key)?;
        let buttons = vec![vec![
            InlineButton::new(STALE_MESSAGE_SEND_BUTTON_TEXT, confirm_data),
            InlineButton::new(STALE_MESSAGE_DISCARD_BUTTON_TEXT, discard_data),
        ]];
        let send_result = if long {
            self.telegram
                .send_message_with_keyboard(chat_id, STALE_MESSAGE_DOCUMENT_PROMPT, &buttons)
                .await
        } else {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    &html,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        };
        match send_result {
            Ok(message_id) => {
                if let Err(error) =
                    lock_store(&self.store).set_pending_action_message_id(&created.key, message_id)
                {
                    tracing::warn!(
                        chat_id,
                        error = %error,
                        "failed to persist stale message confirmation message id"
                    );
                }
                tracing::info!(
                    chat_id,
                    stale_message_secs = self.stale_message_secs,
                    document = long,
                    image = image_stale,
                    album = album_stale,
                    pdf = pdf_stale,
                    voice = voice_stale,
                    "stale message requires confirmation"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    error_kind = telegram_error_kind(&error),
                    "failed to send stale message confirmation; discarding fail-closed"
                );
                let _ = lock_store(&self.store).take_pending_action_for_kind(
                    &created.key,
                    from_id,
                    chat_id,
                    now,
                    PENDING_ACTION_KIND_STALE_MESSAGE,
                );
                self.send_notice_best_effort(
                    chat_id,
                    STALE_MESSAGE_DELIVERY_FAILED_DISCARDED_NOTICE,
                )
                .await;
                Ok(())
            }
        }
    }

    /// Enqueues a plain static reply or notice in the durable outbox,
    /// splitting long text into chunks of at most
    /// [`TELEGRAM_MAX_MESSAGE_CHARS`] characters.
    ///
    /// Agent final answers use [`Dialogue::send_assistant_answer`] instead so
    /// they get Markdown formatting, code-fence-safe splitting, document
    /// delivery for very long output, and run-completion tracking.
    pub async fn send_text(&self, chat_id: i64, text: &str) -> Result<(), RuntimeError> {
        let now_ms = unix_ms_now();
        let messages: Vec<NewOutboxMessage> = split_message(text, TELEGRAM_MAX_MESSAGE_CHARS)
            .into_iter()
            .map(|chunk| NewOutboxMessage::text(chat_id, chunk, now_ms))
            .collect();
        self.enqueue_outbox_messages(&messages)?;
        Ok(())
    }

    /// Enqueues an agent final answer in the durable outbox with deterministic
    /// per-run dedupe keys.
    ///
    /// Answers longer than the document threshold become one Markdown document
    /// row with a Markdown fallback; shorter answers become ordered HTML/plain
    /// chunk rows. The outbox worker handles retries, HTML plain fallback,
    /// document-to-chunk fallback, and marking the run Done only after all
    /// final-answer rows reach a successful terminal state.
    async fn send_assistant_answer(
        &self,
        run_id: i64,
        chat_id: i64,
        text: &str,
    ) -> Result<(), RuntimeError> {
        let messages = build_final_answer_messages(run_id, chat_id, text, unix_ms_now());
        self.enqueue_outbox_messages(&messages)?;
        Ok(())
    }

    fn enqueue_outbox_messages(&self, messages: &[NewOutboxMessage]) -> Result<(), StoreError> {
        if messages.is_empty() {
            return Ok(());
        }
        {
            let store = lock_store(&self.store);
            store.enqueue_outbox_batch(messages)?;
        }
        self.outbox_wake.notify();
        Ok(())
    }

    fn enqueue_run_notice(&self, run: &RunRecord, text: &str) -> Result<(), StoreError> {
        let messages = build_run_notice_messages(run.id, run.chat_id, text, unix_ms_now());
        self.enqueue_outbox_messages(&messages)
    }

    async fn reply(&self, chat_id: i64, text: &str) -> Result<(), RuntimeError> {
        self.send_text(chat_id, text).await?;
        Ok(())
    }

    /// Finds the chat/project-scoped alias for a bound session.
    fn alias_for_session(
        &self,
        chat_id: i64,
        project_name: &str,
        session_id: &str,
    ) -> Result<Option<String>, StoreError> {
        let aliases = lock_store(&self.store).list_aliases(chat_id)?;
        Ok(aliases
            .into_iter()
            .find(|entry| {
                entry.project_name == project_name
                    && entry.session_id == session_id
                    && is_valid_alias(&entry.alias)
            })
            .map(|entry| entry.alias))
    }

    /// Alias lookup used only for safe display labels; failures fall back to
    /// the short session ID instead of exposing store errors or paths.
    fn alias_for_session_best_effort(
        &self,
        chat_id: i64,
        project_name: &str,
        session_id: &str,
    ) -> Option<String> {
        match self.alias_for_session(chat_id, project_name, session_id) {
            Ok(alias) => alias,
            Err(_) => {
                tracing::warn!(chat_id, "session alias label lookup failed");
                None
            }
        }
    }

    /// Enqueues one plain-text switch marker through the durable outbox.
    ///
    /// Logs only a static event and chat identifier; marker text, project
    /// name, alias, and session label are never logged.
    fn emit_switch_marker(
        &self,
        chat_id: i64,
        project_name: &str,
        alias: Option<&str>,
        session_id: Option<&str>,
    ) -> Result<(), StoreError> {
        let marker = switch_marker_text(project_name, alias, session_id);
        let message = NewOutboxMessage::text(chat_id, marker, unix_ms_now());
        self.enqueue_outbox_messages(&[message])?;
        tracing::info!(chat_id, "switch marker enqueued");
        Ok(())
    }

    /// Emits a switch marker for the currently bound session label.
    fn emit_switch_marker_for_binding(
        &self,
        chat_id: i64,
        project_name: Option<&str>,
        session_id: Option<&str>,
    ) -> Result<(), StoreError> {
        let alias = match (project_name, session_id) {
            (Some(project), Some(session)) => {
                self.alias_for_session_best_effort(chat_id, project, session)
            }
            _ => None,
        };
        self.emit_switch_marker(
            chat_id,
            project_name.unwrap_or(SWITCH_MARKER_NONE_LABEL),
            alias.as_deref(),
            session_id,
        )
    }

    async fn validate_alias_target(
        &self,
        chat_id: i64,
        project_path: &Path,
        session_id: &str,
    ) -> Result<Session, AliasTargetError> {
        if !is_valid_session_id(session_id) {
            return Err(AliasTargetError::Failed);
        }
        let session = match self.opencode.get_session(session_id).await {
            Ok(session) => session,
            Err(OpencodeError::Api { status: 404, .. }) => {
                tracing::info!(chat_id, "alias target session not found");
                return Err(AliasTargetError::NotFound);
            }
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    "OpenCode session lookup failed during alias validation"
                );
                return Err(AliasTargetError::Failed);
            }
        };
        if session.is_archived() {
            tracing::info!(chat_id, "alias target rejected: archived");
            return Err(AliasTargetError::Archived);
        }
        if !session_matches_project(&session, project_path) {
            tracing::info!(chat_id, "alias target rejected: project mismatch");
            return Err(AliasTargetError::WrongProject);
        }
        Ok(session)
    }

    fn chat_mode(&self, chat_id: i64) -> Result<ChatMode, StoreError> {
        lock_store(&self.store).get_mode(chat_id)
    }

    fn bridge_without_session(&self, chat_id: i64) -> Result<bool, StoreError> {
        let store = lock_store(&self.store);
        Ok(store.get_mode(chat_id)? == ChatMode::Bridge && store.get_session(chat_id)?.is_none())
    }

    async fn handle_help(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let (project_line, project_name) = match self.current_project(chat_id) {
            Ok(Some((name, _))) => (format!("Project: {name}"), Some(name)),
            Ok(None) => ("Project: none".to_owned(), None),
            Err(_) => {
                tracing::warn!(chat_id, "help project lookup failed");
                ("Project: unavailable".to_owned(), None)
            }
        };
        let snapshot = {
            let store = lock_store(&self.store);
            (|| -> Result<(ChatMode, Option<String>, Option<String>), StoreError> {
                let mode = store.get_mode(chat_id)?;
                let session = store.get_session(chat_id)?;
                let alias = match (project_name.as_deref(), session.as_deref()) {
                    (Some(project), Some(session_id)) => store
                        .list_aliases(chat_id)?
                        .into_iter()
                        .find(|entry| {
                            entry.project_name == project
                                && entry.session_id == session_id
                                && is_valid_alias(&entry.alias)
                        })
                        .map(|entry| entry.alias),
                    _ => None,
                };
                Ok((mode, session, alias))
            })()
        };
        let (mode_line, session_line, mirror_line) = match snapshot {
            Ok((mode, session, alias)) => {
                let mirror = self
                    .mirror_control
                    .state_for(chat_id, mode, session.as_deref());
                (
                    format!("Mode: {}", mode.as_str()),
                    session_display_line(session.as_deref(), alias.as_deref()),
                    mirror.status_line().to_owned(),
                )
            }
            Err(_) => {
                tracing::warn!(chat_id, "help store lookup failed");
                (
                    "Mode: unavailable".to_owned(),
                    "Session: unavailable".to_owned(),
                    "Mirror: unavailable".to_owned(),
                )
            }
        };
        let text =
            format!("{HELP_REPLY}\n{mode_line}\n{project_line}\n{session_line}\n{mirror_line}");
        self.reply(chat_id, &text).await
    }

    async fn handle_mode(
        &self,
        chat_id: i64,
        requested: Option<ModeArg>,
    ) -> Result<(), RuntimeError> {
        let mode = match requested {
            Some(argument) => {
                let mode = match argument {
                    ModeArg::Pult => ChatMode::Pult,
                    ModeArg::Bridge => ChatMode::Bridge,
                };
                let previous = self.chat_mode(chat_id)?;
                {
                    lock_store(&self.store).set_mode(chat_id, mode)?;
                }
                self.mirror_control.request_recheck(chat_id);
                if mode != previous {
                    let project_name = self.trusted_project_name(chat_id)?;
                    let session_id = { lock_store(&self.store).get_session(chat_id)? };
                    self.emit_switch_marker_for_binding(
                        chat_id,
                        project_name.as_deref(),
                        session_id.as_deref(),
                    )?;
                }
                tracing::info!(
                    chat_id,
                    mode = mode.as_str(),
                    "chat mode updated; binding unchanged"
                );
                mode
            }
            None => self.chat_mode(chat_id)?,
        };
        let reply = format!("Mode: {}.", mode.as_str());
        self.reply(chat_id, &reply).await
    }

    async fn handle_new(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let active = {
            let store = lock_store(&self.store);
            match store.get_session(chat_id)? {
                Some(session) => store.active_run(&session)?.is_some(),
                None => false,
            }
        };
        if active {
            return self.reply(chat_id, NEW_BLOCKED_ACTIVE_RUN_REPLY).await;
        }
        match self.ensure_new_session(chat_id).await? {
            Some(_) => {
                self.mirror_control.request_recheck(chat_id);
                self.reply(chat_id, NEW_SESSION_REPLY).await
            }
            None => self.reply(chat_id, NEW_SESSION_FAILED_REPLY).await,
        }
    }

    /// Resolves the current trusted project (name, path) for a chat.
    ///
    /// A stored project name is used only when it still exists in trusted
    /// configuration. A stored name removed from configuration is repaired to
    /// the deterministic first sorted trusted project; its session mapping is
    /// cleared unless that session still has an active run.
    fn current_project(&self, chat_id: i64) -> Result<Option<(String, PathBuf)>, StoreError> {
        let Some(default_name) = self.projects.keys().next().cloned() else {
            return Ok(None);
        };
        let name = {
            let store = lock_store(&self.store);
            match store.get_project(chat_id)? {
                Some(stored) if self.projects.contains_key(&stored) => stored,
                Some(_) => {
                    tracing::info!(
                        chat_id,
                        "stored project is no longer trusted; falling back to default"
                    );
                    let session_active = match store.get_session(chat_id)? {
                        Some(session) => store.active_run(&session)?.is_some(),
                        None => false,
                    };
                    if session_active {
                        store.set_project(chat_id, &default_name)?;
                    } else {
                        store.set_project_and_clear_session(chat_id, &default_name)?;
                    }
                    default_name.clone()
                }
                None => default_name.clone(),
            }
        };
        Ok(self.projects.get(&name).cloned().map(|path| (name, path)))
    }

    /// Resolves the effective trusted project name without mutating stored
    /// project or session mappings (used for mode-switch markers).
    fn trusted_project_name(&self, chat_id: i64) -> Result<Option<String>, StoreError> {
        let Some(default_name) = self.projects.keys().next().cloned() else {
            return Ok(None);
        };
        let name = match lock_store(&self.store).get_project(chat_id)? {
            Some(stored) if self.projects.contains_key(&stored) => stored,
            _ => default_name,
        };
        Ok(self.projects.contains_key(&name).then_some(name))
    }

    async fn handle_projects(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let Some((current, _)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        let mut lines = vec![PROJECTS_HEADER.to_owned()];
        for name in self.projects.keys() {
            if name == &current {
                lines.push(format!("- {name} (current)"));
            } else {
                lines.push(format!("- {name}"));
            }
        }
        self.reply(chat_id, &lines.join("\n")).await
    }

    async fn handle_project(&self, chat_id: i64, name: &str) -> Result<(), RuntimeError> {
        let active = {
            let store = lock_store(&self.store);
            match store.get_session(chat_id)? {
                Some(session) => store.active_run(&session)?.is_some(),
                None => false,
            }
        };
        if active {
            return self.reply(chat_id, PROJECT_BLOCKED_ACTIVE_RUN_REPLY).await;
        }
        let Some((current, _)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        if !self.projects.contains_key(name) {
            return self.reply(chat_id, PROJECT_UNKNOWN_REPLY).await;
        }
        if name == current {
            return self
                .reply(
                    chat_id,
                    &format!("{PROJECT_ALREADY_SELECTED_PREFIX}{name}."),
                )
                .await;
        }
        {
            let store = lock_store(&self.store);
            store.set_project_and_clear_session(chat_id, name)?;
        }
        self.mirror_control.request_recheck(chat_id);
        self.emit_switch_marker(chat_id, name, None, None)?;
        tracing::info!(chat_id, "selected trusted project changed");
        let reply = format!(
            "{PROJECT_SELECTED_PREFIX}{name}. The current session was cleared; use /new or send a message to start a session in this project."
        );
        self.reply(chat_id, &reply).await
    }

    async fn handle_sessions(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let Some((project_name, project_path)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        let sessions = match self
            .opencode
            .list_sessions(&project_path, SESSION_LIST_LIMIT)
            .await
        {
            Ok(sessions) => sessions,
            Err(_) => {
                tracing::warn!(chat_id, "OpenCode session listing failed");
                return self.reply(chat_id, SESSIONS_ERROR_REPLY).await;
            }
        };
        let aliases_result = { lock_store(&self.store).list_aliases(chat_id) };
        let aliases = match aliases_result {
            Ok(aliases) => aliases,
            Err(_) => {
                tracing::warn!(chat_id, "alias listing failed during sessions");
                return self.reply(chat_id, SESSIONS_ERROR_REPLY).await;
            }
        };
        let aliases: BTreeMap<String, String> = aliases
            .into_iter()
            .filter(|entry| {
                entry.project_name == project_name
                    && is_valid_alias(&entry.alias)
                    && is_valid_session_id(&entry.session_id)
            })
            .map(|entry| (entry.session_id, entry.alias))
            .collect();
        let current_session = { lock_store(&self.store).get_session(chat_id)? };
        let mut lines = Vec::new();
        for session in sessions.into_iter().take(SESSION_LIST_LIMIT as usize) {
            if !is_valid_session_id(&session.id)
                || !session_in_list_for_project(&session, &project_path)
            {
                continue;
            }
            let title = sanitize_session_title(session.title.as_deref());
            let mut line = match aliases.get(&session.id) {
                Some(alias) => format!(
                    "- {} ({}) — {}",
                    alias,
                    short_session_id(&session.id),
                    title
                ),
                None => format!("- {} — {}", session.id, title),
            };
            if current_session.as_deref() == Some(session.id.as_str()) {
                line.push_str(" (current)");
            }
            lines.push(line);
        }
        if lines.is_empty() {
            let reply = format!("{NO_SESSIONS_PREFIX}{project_name}. Use /new to create one.");
            return self.reply(chat_id, &reply).await;
        }
        let text = format!(
            "{SESSIONS_HEADER_PREFIX}{project_name}:\n{}",
            lines.join("\n")
        );
        self.reply(chat_id, &text).await
    }

    async fn handle_resume(&self, chat_id: i64, argument: &str) -> Result<(), RuntimeError> {
        if !is_valid_session_id(argument) {
            return self.reply(chat_id, RESUME_INVALID_ARGUMENT_REPLY).await;
        }
        let active = {
            let store = lock_store(&self.store);
            match store.get_session(chat_id)? {
                Some(session) => store.active_run(&session)?.is_some(),
                None => false,
            }
        };
        if active {
            return self.reply(chat_id, RESUME_BLOCKED_ACTIVE_RUN_REPLY).await;
        }
        let Some((project_name, project_path)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        let mut resolved_alias: Option<String> = None;
        let mut target_session_id = argument.to_owned();
        if is_valid_alias(argument) {
            let lookup = (|| -> Result<(Option<String>, bool), StoreError> {
                let store = lock_store(&self.store);
                let resolved = store.resolve_alias(chat_id, &project_name, argument)?;
                if resolved.is_some() {
                    return Ok((resolved, false));
                }
                let other_project = store
                    .list_aliases(chat_id)?
                    .into_iter()
                    .any(|entry| entry.alias == argument && entry.project_name != project_name);
                Ok((None, other_project))
            })();
            match lookup {
                Ok((Some(session_id), _)) => {
                    resolved_alias = Some(argument.to_owned());
                    target_session_id = session_id;
                }
                Ok((None, true)) => {
                    tracing::info!(chat_id, "resume rejected: alias belongs to another project");
                    return self.reply(chat_id, ALIAS_OTHER_PROJECT_REPLY).await;
                }
                Ok((None, false)) => {}
                Err(_) => {
                    tracing::warn!(chat_id, "alias lookup failed during resume; failing closed");
                    return self.reply(chat_id, RESUME_ALIAS_STORE_FAILED_REPLY).await;
                }
            }
        }
        if !is_valid_session_id(&target_session_id) {
            tracing::warn!(chat_id, "resolved resume target is not a safe session id");
            return self.reply(chat_id, RESUME_SESSION_FAILED_REPLY).await;
        }
        let session = match self.opencode.get_session(&target_session_id).await {
            Ok(session) => session,
            Err(OpencodeError::Api { status: 404, .. }) => {
                tracing::info!(chat_id, "resume target session not found");
                return self.reply(chat_id, RESUME_SESSION_NOT_FOUND_REPLY).await;
            }
            Err(_) => {
                tracing::warn!(chat_id, "OpenCode session lookup failed during resume");
                return self.reply(chat_id, RESUME_SESSION_FAILED_REPLY).await;
            }
        };
        if session.is_archived() {
            tracing::info!(chat_id, "resume target rejected: archived");
            return self.reply(chat_id, RESUME_SESSION_ARCHIVED_REPLY).await;
        }
        if !session_matches_project(&session, &project_path) {
            tracing::info!(chat_id, "resume target rejected: project mismatch");
            return self.reply(chat_id, RESUME_WRONG_PROJECT_REPLY).await;
        }
        let active_sessions = match self.opencode.active_sessions().await {
            Ok(sessions) => sessions,
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    "OpenCode active-session check failed during resume"
                );
                return self.reply(chat_id, RESUME_ACTIVE_CHECK_FAILED_REPLY).await;
            }
        };
        if active_sessions.iter().any(|id| id == &target_session_id) {
            return self.reply(chat_id, RESUME_SESSION_ACTIVE_REPLY).await;
        }
        let local_active = {
            let store = lock_store(&self.store);
            if store.active_run(&target_session_id)?.is_some() {
                true
            } else {
                store.set_session(chat_id, &target_session_id)?;
                false
            }
        };
        if local_active {
            return self.reply(chat_id, RESUME_SESSION_ACTIVE_REPLY).await;
        }
        let alias_label = match resolved_alias {
            Some(alias) => Some(alias),
            None => self.alias_for_session_best_effort(chat_id, &project_name, &target_session_id),
        };
        self.mirror_control.request_recheck(chat_id);
        self.emit_switch_marker(
            chat_id,
            &project_name,
            alias_label.as_deref(),
            Some(&target_session_id),
        )?;
        let title = sanitize_session_title(session.title.as_deref());
        let display = match &alias_label {
            Some(alias) => format!("{alias} ({target_session_id})"),
            None => target_session_id.clone(),
        };
        let reply = if title == UNTITLED_SESSION_TITLE {
            format!("{RESUMED_SESSION_PREFIX}{display}.")
        } else {
            format!("{RESUMED_SESSION_PREFIX}{display} ({title}).")
        };
        tracing::info!(chat_id, "session resumed from current trusted project");
        self.reply(chat_id, &reply).await
    }

    async fn handle_alias(
        &self,
        chat_id: i64,
        alias: &str,
        target: Option<&str>,
    ) -> Result<(), RuntimeError> {
        if !is_valid_alias(alias) {
            return self.reply(chat_id, ALIAS_INVALID_ARGUMENT_REPLY).await;
        }
        let Some((project_name, project_path)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        let target_session = match target {
            Some(session_id) => {
                if !is_valid_session_id(session_id) {
                    return self.reply(chat_id, ALIAS_INVALID_ARGUMENT_REPLY).await;
                }
                session_id.to_owned()
            }
            None => {
                let bound = { lock_store(&self.store).get_session(chat_id)? };
                let Some(session_id) = bound else {
                    return self.reply(chat_id, ALIAS_NO_SESSION_REPLY).await;
                };
                if !is_valid_session_id(&session_id) {
                    tracing::warn!(chat_id, "stored session id is not safe for alias save");
                    return self.reply(chat_id, ALIAS_SESSION_FAILED_REPLY).await;
                }
                session_id
            }
        };
        if let Err(error) = self
            .validate_alias_target(chat_id, &project_path, &target_session)
            .await
        {
            return self.reply(chat_id, error.static_reply()).await;
        }
        enum AliasSaveOutcome {
            Set,
            AlreadySet,
            Updated,
        }
        let save_result: Result<AliasSaveOutcome, &'static str> = (|| {
            let store = lock_store(&self.store);
            let aliases = store
                .list_aliases(chat_id)
                .map_err(|_| ALIAS_STORE_FAILED_REPLY)?;
            if let Some(existing) = aliases.iter().find(|entry| entry.alias == alias) {
                if existing.project_name == project_name && existing.session_id == target_session {
                    return Ok(AliasSaveOutcome::AlreadySet);
                }
                return Err(ALIAS_CONFLICT_REPLY);
            }
            let updated = aliases
                .iter()
                .any(|entry| entry.session_id == target_session);
            if let Some(existing) = aliases
                .iter()
                .find(|entry| entry.session_id == target_session)
                && existing.project_name != project_name
            {
                return Err(ALIAS_CONFLICT_REPLY);
            }
            match store.upsert_alias(chat_id, &project_name, &target_session, alias) {
                Ok(_) if updated => Ok(AliasSaveOutcome::Updated),
                Ok(_) => Ok(AliasSaveOutcome::Set),
                Err(error) => Err(alias_save_store_reply(&error)),
            }
        })();
        let outcome = match save_result {
            Ok(outcome) => outcome,
            Err(reply) => {
                tracing::info!(chat_id, "alias save refused or failed");
                return self.reply(chat_id, reply).await;
            }
        };
        let short = short_session_id(&target_session);
        let reply = match outcome {
            AliasSaveOutcome::Set => format!("{ALIAS_SET_PREFIX}{alias} ({short})."),
            AliasSaveOutcome::AlreadySet => {
                format!("{ALIAS_ALREADY_SET_PREFIX}{alias} ({short}).")
            }
            AliasSaveOutcome::Updated => format!("{ALIAS_UPDATED_PREFIX}{alias} ({short})."),
        };
        tracing::info!(chat_id, "alias saved for current trusted project session");
        self.reply(chat_id, &reply).await
    }

    async fn handle_aliases(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let aliases_result = { lock_store(&self.store).list_aliases(chat_id) };
        let aliases = match aliases_result {
            Ok(aliases) => aliases,
            Err(error) => {
                tracing::warn!(chat_id, "alias listing failed");
                return self.reply(chat_id, aliases_list_store_reply(&error)).await;
            }
        };
        let visible: Vec<_> = aliases
            .into_iter()
            .filter(|entry| {
                self.projects.contains_key(&entry.project_name)
                    && is_valid_alias(&entry.alias)
                    && is_valid_session_id(&entry.session_id)
            })
            .collect();
        if visible.is_empty() {
            return self.reply(chat_id, ALIASES_EMPTY_REPLY).await;
        }
        let total = visible.len();
        let mut lines = vec![ALIASES_HEADER.to_owned()];
        for entry in visible.iter().take(ALIAS_LIST_LIMIT) {
            lines.push(format!(
                "- {} / {} ({})",
                entry.project_name,
                entry.alias,
                short_session_id(&entry.session_id)
            ));
        }
        if total > ALIAS_LIST_LIMIT {
            lines.push(format!("… and {} more aliases.", total - ALIAS_LIST_LIMIT));
        }
        tracing::debug!(
            chat_id,
            total,
            shown = total.min(ALIAS_LIST_LIMIT),
            "listed session aliases"
        );
        self.reply(chat_id, &lines.join("\n")).await
    }

    async fn handle_unalias(&self, chat_id: i64, alias: &str) -> Result<(), RuntimeError> {
        if !is_valid_alias(alias) {
            return self.reply(chat_id, UNALIAS_INVALID_ARGUMENT_REPLY).await;
        }
        let delete_result = { lock_store(&self.store).delete_alias(chat_id, alias) };
        let removed = match delete_result {
            Ok(removed) => removed,
            Err(error) => {
                tracing::warn!(chat_id, "alias delete failed");
                return self.reply(chat_id, unalias_store_reply(&error)).await;
            }
        };
        let reply = if removed {
            format!("{ALIAS_REMOVED_PREFIX}{alias}.")
        } else {
            format!("{ALIAS_NOT_FOUND_PREFIX}{alias}.")
        };
        tracing::info!(chat_id, removed, "alias delete processed");
        self.reply(chat_id, &reply).await
    }

    async fn handle_models(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let Some((project_name, project_path)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        let catalog = match self.opencode.list_models(&project_path).await {
            Ok(models) => models,
            Err(_) => {
                tracing::warn!(chat_id, "OpenCode model listing failed");
                return self.reply(chat_id, MODELS_ERROR_REPLY).await;
            }
        };
        let models = enabled_catalog_models(&catalog);
        if models.is_empty() {
            tracing::debug!(chat_id, "no enabled chat models available");
            let reply = format!("{NO_MODELS_PREFIX}{project_name}.");
            return self.reply(chat_id, &reply).await;
        }
        let current_session = { lock_store(&self.store).get_session(chat_id)? };
        let current_model = match current_session.as_deref() {
            Some(session_id) if is_valid_session_id(session_id) => {
                match self.opencode.get_session(session_id).await {
                    Ok(session) if session_matches_project(&session, &project_path) => {
                        session.model.filter(|model| {
                            is_valid_model_provider_id(&model.provider_id)
                                && is_valid_model_id(&model.id)
                        })
                    }
                    Ok(_) => None,
                    Err(_) => {
                        tracing::debug!(chat_id, "model list current-session lookup failed");
                        None
                    }
                }
            }
            _ => None,
        };
        let total = models.len();
        let mut lines = vec![format!("{MODELS_HEADER_PREFIX}{project_name}:")];
        for model in models.iter().take(MODEL_LIST_LIMIT) {
            let mut line = format!("- {}/{}", model.provider_id, model.model_id);
            if let Some(name) = sanitize_model_name(model.name.as_deref()) {
                line.push_str(" — ");
                line.push_str(&name);
            }
            if current_model.as_ref().is_some_and(|current| {
                current.provider_id == model.provider_id && current.id == model.model_id
            }) {
                line.push_str(" (current)");
            }
            lines.push(line);
        }
        if total > MODEL_LIST_LIMIT {
            let remaining = total - MODEL_LIST_LIMIT;
            lines.push(format!(
                "… and {remaining} more models (showing first {MODEL_LIST_LIMIT} of {total}). Use /model <provider/model> to select an available model."
            ));
        }
        tracing::debug!(chat_id, total, "listed available models");
        self.reply(chat_id, &lines.join("\n")).await
    }

    async fn handle_model(&self, chat_id: i64, reference: &str) -> Result<(), RuntimeError> {
        let Some((provider, model, requested_variant)) = split_model_reference(reference) else {
            return self.reply(chat_id, MODEL_INVALID_ARGUMENT_REPLY).await;
        };
        let Some((_project_name, project_path)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        let (session, active) = {
            let store = lock_store(&self.store);
            let session = store.get_session(chat_id)?;
            let active = match session.as_deref() {
                Some(session_id) => store.active_run(session_id)?.is_some(),
                None => false,
            };
            (session, active)
        };
        let Some(session_id) = session else {
            return self.reply(chat_id, MODEL_NO_SESSION_REPLY).await;
        };
        if active {
            return self.reply(chat_id, MODEL_BLOCKED_ACTIVE_RUN_REPLY).await;
        }
        if !is_valid_session_id(&session_id) {
            tracing::warn!(chat_id, "stored session id is not safe for model selection");
            return self.reply(chat_id, MODEL_SESSION_FAILED_REPLY).await;
        }
        let session_info = match self.opencode.get_session(&session_id).await {
            Ok(session) => session,
            Err(OpencodeError::Api { status: 404, .. }) => {
                tracing::info!(chat_id, "model selection session not found");
                return self.reply(chat_id, MODEL_SESSION_NOT_FOUND_REPLY).await;
            }
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    "OpenCode session lookup failed during model selection"
                );
                return self.reply(chat_id, MODEL_SESSION_FAILED_REPLY).await;
            }
        };
        if !session_matches_project(&session_info, &project_path) {
            tracing::info!(chat_id, "model selection rejected: project mismatch");
            return self.reply(chat_id, MODEL_WRONG_PROJECT_REPLY).await;
        }
        let catalog = match self.opencode.list_models(&project_path).await {
            Ok(models) => models,
            Err(_) => {
                tracing::warn!(chat_id, "OpenCode model listing failed during selection");
                return self.reply(chat_id, MODELS_ERROR_REPLY).await;
            }
        };
        let models = enabled_catalog_models(&catalog);
        let Some(selected) = models
            .iter()
            .find(|candidate| candidate.provider_id == provider && candidate.model_id == model)
        else {
            return self.reply(chat_id, MODEL_UNKNOWN_REPLY).await;
        };
        let selected_variant = match requested_variant {
            None => None,
            Some(variant) => match validate_model_variant(selected, variant) {
                Ok(selection) => selection,
                Err(reply) => return self.reply(chat_id, &reply).await,
            },
        };
        let model_ref = ModelRef {
            id: selected.model_id.clone(),
            provider_id: selected.provider_id.clone(),
            variant: selected_variant,
        };
        match self
            .opencode
            .set_session_model(&session_id, &model_ref)
            .await
        {
            Ok(()) => {
                tracing::info!(chat_id, "model selected for current session");
                let variant_suffix = requested_variant
                    .map(|variant| format!("#{variant}"))
                    .unwrap_or_default();
                let reply = format!(
                    "{MODEL_SELECTED_PREFIX}{}/{}{variant_suffix}.",
                    selected.provider_id, selected.model_id
                );
                self.reply(chat_id, &reply).await
            }
            Err(_) => {
                tracing::warn!(chat_id, "OpenCode session model update failed");
                self.reply(chat_id, MODEL_SET_FAILED_REPLY).await
            }
        }
    }

    async fn handle_variant(&self, chat_id: i64, name: &str) -> Result<(), RuntimeError> {
        if !is_valid_model_variant(name) {
            return self.reply(chat_id, VARIANT_INVALID_ARGUMENT_REPLY).await;
        }
        let Some((_project_name, project_path)) = self.current_project(chat_id)? else {
            return self.reply(chat_id, NO_PROJECTS_REPLY).await;
        };
        let (session, active) = {
            let store = lock_store(&self.store);
            let session = store.get_session(chat_id)?;
            let active = match session.as_deref() {
                Some(session_id) => store.active_run(session_id)?.is_some(),
                None => false,
            };
            (session, active)
        };
        let Some(session_id) = session else {
            return self.reply(chat_id, MODEL_NO_SESSION_REPLY).await;
        };
        if active {
            return self.reply(chat_id, MODEL_BLOCKED_ACTIVE_RUN_REPLY).await;
        }
        if !is_valid_session_id(&session_id) {
            tracing::warn!(
                chat_id,
                "stored session id is not safe for variant selection"
            );
            return self.reply(chat_id, MODEL_SESSION_FAILED_REPLY).await;
        }
        let session_info = match self.opencode.get_session(&session_id).await {
            Ok(session) => session,
            Err(OpencodeError::Api { status: 404, .. }) => {
                tracing::info!(chat_id, "variant selection session not found");
                return self.reply(chat_id, MODEL_SESSION_NOT_FOUND_REPLY).await;
            }
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    "OpenCode session lookup failed during variant selection"
                );
                return self.reply(chat_id, MODEL_SESSION_FAILED_REPLY).await;
            }
        };
        if !session_matches_project(&session_info, &project_path) {
            tracing::info!(chat_id, "variant selection rejected: project mismatch");
            return self.reply(chat_id, MODEL_WRONG_PROJECT_REPLY).await;
        }
        let Some(current_model) = session_info.model.as_ref().filter(|model| {
            is_valid_model_provider_id(&model.provider_id)
                && is_valid_model_id(&model.id)
                && model.variant.as_deref().is_none_or(is_valid_model_variant)
        }) else {
            tracing::info!(
                chat_id,
                "variant selection rejected: no valid selected model"
            );
            return self.reply(chat_id, VARIANT_NO_MODEL_REPLY).await;
        };
        let catalog = match self.opencode.list_models(&project_path).await {
            Ok(models) => models,
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    "OpenCode model listing failed during variant selection"
                );
                return self.reply(chat_id, MODELS_ERROR_REPLY).await;
            }
        };
        let models = enabled_catalog_models(&catalog);
        let Some(selected) = models.iter().find(|candidate| {
            candidate.provider_id == current_model.provider_id
                && candidate.model_id == current_model.id
        }) else {
            tracing::info!(
                chat_id,
                "variant selection rejected: model not in enabled catalog"
            );
            return self.reply(chat_id, VARIANT_MODEL_UNAVAILABLE_REPLY).await;
        };
        let selected_variant = match validate_model_variant(selected, name) {
            Ok(selection) => selection,
            Err(reply) => return self.reply(chat_id, &reply).await,
        };
        let model_ref = ModelRef {
            id: selected.model_id.clone(),
            provider_id: selected.provider_id.clone(),
            variant: selected_variant,
        };
        match self
            .opencode
            .set_session_model(&session_id, &model_ref)
            .await
        {
            Ok(()) => {
                tracing::info!(chat_id, "model variant selected for current session");
                let reply = format!(
                    "{VARIANT_SELECTED_PREFIX}{}/{}#{name}.",
                    selected.provider_id, selected.model_id
                );
                self.reply(chat_id, &reply).await
            }
            Err(_) => {
                tracing::warn!(chat_id, "OpenCode session model variant update failed");
                self.reply(chat_id, VARIANT_SET_FAILED_REPLY).await
            }
        }
    }

    /// Creates a new OpenCode session with a client-generated ID in the
    /// selected trusted project and stores the chat mapping. Returns `Ok(None)`
    /// when OpenCode fails or returns an unusable ID; failures are logged
    /// without paths, titles, or secrets.
    async fn ensure_new_session(&self, chat_id: i64) -> Result<Option<String>, StoreError> {
        let Some((project_name, project_path)) = self.current_project(chat_id)? else {
            tracing::warn!(
                chat_id,
                "no trusted project configured for session creation"
            );
            return Ok(None);
        };
        {
            let store = lock_store(&self.store);
            if store.get_project(chat_id)?.as_deref() != Some(project_name.as_str()) {
                store.set_project(chat_id, &project_name)?;
            }
        }
        let session_id = format!("ses_{}", Uuid::new_v4().simple());
        let request = CreateSessionRequest {
            id: Some(session_id),
            location: SessionLocation {
                directory: project_path.clone(),
            },
            title: Some("GhostLink".to_owned()),
        };
        let created = match self.opencode.create_session(&request).await {
            Ok(session) => session,
            Err(_) => {
                tracing::warn!(chat_id, "OpenCode session creation failed");
                return Ok(None);
            }
        };
        if !is_valid_session_id(&created.id) {
            tracing::warn!(chat_id, "OpenCode returned an unusable session id");
            return Ok(None);
        }
        if let Some(location) = &created.location
            && location.directory.as_os_str() != project_path.as_os_str()
        {
            tracing::warn!(
                chat_id,
                "OpenCode returned a session in an unexpected location"
            );
            return Ok(None);
        }
        lock_store(&self.store).set_session(chat_id, &created.id)?;
        let alias = self.alias_for_session_best_effort(chat_id, &project_name, &created.id);
        self.emit_switch_marker(chat_id, &project_name, alias.as_deref(), Some(&created.id))?;
        Ok(Some(created.id))
    }

    async fn handle_status(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let health = self.opencode.health().await;
        let online = health.is_ok();
        let backend_line = match health {
            Ok(info) => format!("OpenCode: connected (version {})", info.version),
            Err(_) => {
                tracing::debug!(chat_id, "OpenCode health check failed");
                "OpenCode: unavailable".to_owned()
            }
        };
        let (project_line, project_name) = match self.current_project(chat_id) {
            Ok(Some((name, _))) => (format!("Project: {name}"), Some(name)),
            Ok(None) => ("Project: none".to_owned(), None),
            Err(_) => {
                tracing::warn!(chat_id, "status project lookup failed");
                ("Project: unavailable".to_owned(), None)
            }
        };
        let snapshot = {
            let store = lock_store(&self.store);
            (|| -> Result<StatusSnapshot, StoreError> {
                let mode = store.get_mode(chat_id)?;
                let session = store.get_session(chat_id)?;
                let alias = match (project_name.as_deref(), session.as_deref()) {
                    (Some(project), Some(session_id)) => store
                        .list_aliases(chat_id)?
                        .into_iter()
                        .find(|entry| {
                            entry.project_name == project
                                && entry.session_id == session_id
                                && is_valid_alias(&entry.alias)
                        })
                        .map(|entry| entry.alias),
                    _ => None,
                };
                let active = match session.as_deref() {
                    Some(session_id) => store.active_run(session_id)?.map(|run| run.status),
                    None => None,
                };
                let permissions = store
                    .list_unconsumed_permission_actions()?
                    .into_iter()
                    .filter(|action| action.chat_id == chat_id)
                    .count();
                let forms = store
                    .list_active_forms()?
                    .into_iter()
                    .filter(|form| form.chat_id == chat_id)
                    .count();
                Ok((mode, session, alias, active, permissions, forms))
            })()
        };
        let (
            mode_line,
            session_line,
            run_line,
            confirmations_line,
            forms_line,
            mirror_line,
            current_session_id,
            snapshot_ok,
        ) = match snapshot {
            Ok((mode, session, alias, active, permissions, forms)) => {
                let mode_line = format!("Mode: {}", mode.as_str());
                let session_line = session_display_line(session.as_deref(), alias.as_deref());
                let run_line = match active {
                    Some(status) => format!("Active run: {}", status_label(status)),
                    None => "Active run: none".to_owned(),
                };
                let mirror_line = self
                    .mirror_control
                    .state_for(chat_id, mode, session.as_deref())
                    .status_line()
                    .to_owned();
                (
                    mode_line,
                    session_line,
                    run_line,
                    format!("Pending confirmations: {permissions}"),
                    format!("Pending forms: {forms}"),
                    mirror_line,
                    session,
                    true,
                )
            }
            Err(_) => {
                tracing::warn!(chat_id, "status store lookup failed");
                (
                    "Mode: unavailable".to_owned(),
                    "Session: unavailable".to_owned(),
                    "Active run: unavailable".to_owned(),
                    "Pending confirmations: unavailable".to_owned(),
                    "Pending forms: unavailable".to_owned(),
                    "Mirror: unavailable".to_owned(),
                    None,
                    false,
                )
            }
        };
        let model_line = if !snapshot_ok {
            "Model: unavailable".to_owned()
        } else {
            match current_session_id.as_deref() {
                None => "Model: none".to_owned(),
                Some(session_id) if !online || !is_valid_session_id(session_id) => {
                    "Model: unavailable".to_owned()
                }
                Some(session_id) => match self.opencode.get_session(session_id).await {
                    Ok(session) => match session.model.as_ref() {
                        None => "Model: none".to_owned(),
                        Some(model)
                            if !is_valid_model_provider_id(&model.provider_id)
                                || !is_valid_model_id(&model.id) =>
                        {
                            tracing::warn!(chat_id, "status returned an invalid session model");
                            "Model: unavailable".to_owned()
                        }
                        Some(model) => {
                            let mut displayed = format!("{}/{}", model.provider_id, model.id);
                            if let Some(variant) = model
                                .variant
                                .as_deref()
                                .filter(|variant| is_valid_model_variant(variant))
                            {
                                displayed.push('#');
                                displayed.push_str(variant);
                            }
                            format!("Model: {displayed}")
                        }
                    },
                    Err(_) => {
                        tracing::warn!(chat_id, "status session model lookup failed");
                        "Model: unavailable".to_owned()
                    }
                },
            }
        };
        let text = format!(
            "GhostLink is running.\n{backend_line}\n{mode_line}\n{project_line}\n{session_line}\n{model_line}\n{run_line}\n{confirmations_line}\n{forms_line}\n{mirror_line}"
        );
        self.reply(chat_id, &text).await
    }

    async fn handle_plain_text(
        self: &Arc<Self>,
        accepted: &AcceptedUpdate,
    ) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        if self.bridge_without_session(chat_id)? {
            tracing::info!(
                chat_id,
                "bridge input refused: no bound session; no download, session, run, or queue"
            );
            return self.reply(chat_id, BRIDGE_NO_SESSION_REPLY).await;
        }
        match accepted.attachment() {
            Some(MessageAttachment::Unsupported) => {
                tracing::info!(chat_id, "unsupported media attachment refused");
                return self
                    .reply(chat_id, ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY)
                    .await;
            }
            Some(MessageAttachment::Image(attachment)) => {
                return self
                    .handle_media_prompt(accepted, vec![attachment.clone()], false)
                    .await;
            }
            Some(MessageAttachment::Pdf(attachment)) => {
                return self.handle_pdf_prompt(accepted, attachment.clone()).await;
            }
            Some(MessageAttachment::Voice(attachment)) => {
                return self.handle_voice_prompt(accepted, attachment.clone()).await;
            }
            Some(MessageAttachment::Album(attachments)) => {
                return self
                    .handle_media_prompt(accepted, attachments.clone(), true)
                    .await;
            }
            None => {}
        }
        let Some(text) = accepted.text().filter(|text| !text.trim().is_empty()) else {
            return self.reply(chat_id, ONLY_TEXT_SUPPORTED_REPLY).await;
        };

        let existing_session = { lock_store(&self.store).get_session(chat_id)? };
        if let Some(session_id) = existing_session.as_deref()
            && !text.trim_start().starts_with('/')
        {
            let now = self.now();
            let next_key = Uuid::new_v4().simple().to_string();
            let next_expires_at = now.saturating_add(self.confirmation_ttl_secs);
            let outcome = {
                let store = lock_store(&self.store);
                store.answer_form_text(
                    session_id,
                    chat_id,
                    accepted.from_id(),
                    text,
                    &next_key,
                    next_expires_at,
                    now,
                )?
            };
            match outcome {
                FormTextOutcome::NoActiveForm => {}
                FormTextOutcome::OptionOnly { form_id } => {
                    tracing::debug!(
                        chat_id,
                        session_id,
                        form_id = %form_id,
                        "text reply for option-only form field ignored; reminder sent"
                    );
                    return self.reply(chat_id, FORM_OPTION_ONLY_REMINDER).await;
                }
                FormTextOutcome::Expired { form_id, .. } => {
                    tracing::info!(
                        chat_id,
                        session_id,
                        form_id = %form_id,
                        "text arrived for an expired form; expiring it"
                    );
                    self.expire_form_by_id_best_effort(&form_id).await;
                    return Ok(());
                }
                FormTextOutcome::Advanced {
                    form,
                    consumed_actions,
                    next_action_key,
                } => {
                    let sent = self
                        .handle_form_advanced(form, consumed_actions, next_action_key, now)
                        .await?;
                    tracing::info!(
                        chat_id,
                        form_advanced = sent,
                        "plain text routed to form answer"
                    );
                    return Ok(());
                }
                FormTextOutcome::Submit {
                    form,
                    consumed_actions,
                } => {
                    self.handle_form_submit(form, consumed_actions, now).await?;
                    tracing::info!(chat_id, "plain text completed form answer");
                    return Ok(());
                }
            }
        }

        let session = match existing_session {
            Some(session) => session,
            None => {
                if self.chat_mode(chat_id)? == ChatMode::Bridge {
                    return self.reply(chat_id, BRIDGE_NO_SESSION_REPLY).await;
                }
                match self.ensure_new_session(chat_id).await? {
                    Some(session) => session,
                    None => return self.reply(chat_id, PROMPT_SESSION_FAILED_REPLY).await,
                }
            }
        };

        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        let created_run = {
            let _start_guard = lock_queue_start(&self.queue_start_lock);
            let store = lock_store(&self.store);
            if store.active_run(&session)?.is_some() {
                None
            } else {
                self.mark_in_flight(&session);
                let created = store.create_run(chat_id, &session, Some(&prompt_id), self.now());
                match created {
                    Ok(run) => Some(run),
                    Err(StoreError::ActiveRunExists { .. }) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        None
                    }
                    Err(error) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        return Err(error.into());
                    }
                }
            }
        };
        let Some(run) = created_run else {
            return self
                .handle_busy_prompt(chat_id, accepted.from_id(), &session, text, Vec::new())
                .await;
        };

        let mode = self.chat_mode(chat_id)?;
        let request = PromptRequest {
            id: Some(prompt_id),
            text: append_telegram_marker(text.to_owned(), mode),
            delivery: Delivery::Queue,
            resume: Some(true),
            files: Vec::new(),
        };
        let result = self.opencode.prompt(&session, &request).await;

        match result {
            Ok(_) => {
                self.clear_in_flight(&session);
                tracing::info!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    "prompt accepted by OpenCode"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    error = %error,
                    "OpenCode prompt failed; run will not be retried automatically"
                );
                self.stop_streaming(run.id).await;
                let transition = self.transition_run(run.id, RunStatus::Failed);
                self.clear_in_flight(&session);
                transition?;
                self.reply(chat_id, PROMPT_FAILED_REPLY).await
            }
        }
    }

    async fn handle_media_prompt(
        self: &Arc<Self>,
        accepted: &AcceptedUpdate,
        images: Vec<ImageAttachment>,
        is_album: bool,
    ) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        let caption = accepted.text().unwrap_or("");
        let item_count = images.len();
        if let Some(reply) = media_metadata_refusal(&images, is_album) {
            tracing::info!(
                chat_id,
                images = item_count,
                album = is_album,
                "media attachment metadata refused without download"
            );
            return self.reply(chat_id, reply).await;
        }
        let stored_attachments = stored_media_attachments(&images);
        let existing_session = { lock_store(&self.store).get_session(chat_id)? };
        if let Some(session) = existing_session.as_deref() {
            let busy_before_download = {
                let store = lock_store(&self.store);
                store.active_run(session)?.is_some()
            };
            if busy_before_download {
                return self
                    .handle_busy_prompt(
                        chat_id,
                        accepted.from_id(),
                        session,
                        caption,
                        stored_attachments,
                    )
                    .await;
            }
        }

        // Prepare all media before creating a session or run so any failure
        // returns the static refusal without an OpenCode call or run.
        let prepared = match self.prepare_media_prompt(chat_id, &images, is_album).await {
            MediaPreparation::Ready(prepared) => prepared,
            MediaPreparation::Refused(reply) => return self.reply(chat_id, reply).await,
        };
        let session = match existing_session {
            Some(session) => session,
            None => {
                if self.chat_mode(chat_id)? == ChatMode::Bridge {
                    return self.reply(chat_id, BRIDGE_NO_SESSION_REPLY).await;
                }
                match self.ensure_new_session(chat_id).await? {
                    Some(session) => session,
                    None => return self.reply(chat_id, PROMPT_SESSION_FAILED_REPLY).await,
                }
            }
        };

        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        let created_run = {
            let _start_guard = lock_queue_start(&self.queue_start_lock);
            let store = lock_store(&self.store);
            if store.active_run(&session)?.is_some() {
                None
            } else {
                self.mark_in_flight(&session);
                let created = store.create_run(chat_id, &session, Some(&prompt_id), self.now());
                match created {
                    Ok(run) => Some(run),
                    Err(StoreError::ActiveRunExists { .. }) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        None
                    }
                    Err(error) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        return Err(error.into());
                    }
                }
            }
        };
        let Some(run) = created_run else {
            drop(prepared);
            return self
                .handle_busy_prompt(
                    chat_id,
                    accepted.from_id(),
                    &session,
                    caption,
                    stored_attachments,
                )
                .await;
        };

        let prepared_count = prepared.images.len();
        let prepared_bytes: usize = prepared.images.iter().map(|image| image.bytes.len()).sum();
        let single_mime = (!is_album).then(|| images[0].mime);
        let mode = self.chat_mode(chat_id)?;
        let request = build_media_prompt_request(prompt_id, caption, &prepared, mode);
        drop(prepared);
        let result = self.opencode.prompt(&session, &request).await;
        match result {
            Ok(_) => {
                self.clear_in_flight(&session);
                if let Some(mime) = single_mime {
                    tracing::info!(
                        chat_id,
                        run_id = run.id,
                        session_id = %session,
                        mime = mime.as_str(),
                        "image prompt accepted by OpenCode"
                    );
                } else {
                    tracing::info!(
                        chat_id,
                        run_id = run.id,
                        session_id = %session,
                        images = prepared_count,
                        bytes = prepared_bytes,
                        "album prompt accepted by OpenCode"
                    );
                }
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    error_kind = opencode_error_kind(&error),
                    status = opencode_error_http_status(&error),
                    "OpenCode image prompt failed; run will not be retried automatically"
                );
                self.stop_streaming(run.id).await;
                let transition = self.transition_run(run.id, RunStatus::Failed);
                self.clear_in_flight(&session);
                transition?;
                self.reply(chat_id, PROMPT_FAILED_REPLY).await
            }
        }
    }

    async fn handle_pdf_prompt(
        self: &Arc<Self>,
        accepted: &AcceptedUpdate,
        pdf: PdfAttachment,
    ) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        let caption = accepted.text().unwrap_or("");
        if let Some(reply) = pdf_metadata_refusal(&pdf) {
            tracing::info!(chat_id, "pdf attachment metadata refused without download");
            return self.reply(chat_id, reply).await;
        }
        let stored_attachments = vec![MediaAttachment::Pdf(pdf.clone())];
        let existing_session = { lock_store(&self.store).get_session(chat_id)? };
        if let Some(session) = existing_session.as_deref() {
            let busy_before_download = {
                let store = lock_store(&self.store);
                store.active_run(session)?.is_some()
            };
            if busy_before_download {
                return self
                    .handle_busy_prompt(
                        chat_id,
                        accepted.from_id(),
                        session,
                        caption,
                        stored_attachments,
                    )
                    .await;
            }
        }

        // Download, validate magic, and extract bounded text before creating a
        // session or run so any failure returns a static refusal without an
        // OpenCode call or orphan session.
        let prepared = match self.prepare_pdf_prompt(chat_id, &pdf).await {
            PdfPreparation::Ready(prepared) => prepared,
            PdfPreparation::Refused(reply) => return self.reply(chat_id, reply).await,
        };
        let session = match existing_session {
            Some(session) => session,
            None => {
                if self.chat_mode(chat_id)? == ChatMode::Bridge {
                    return self.reply(chat_id, BRIDGE_NO_SESSION_REPLY).await;
                }
                match self.ensure_new_session(chat_id).await? {
                    Some(session) => session,
                    None => return self.reply(chat_id, PROMPT_SESSION_FAILED_REPLY).await,
                }
            }
        };

        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        let created_run = {
            let _start_guard = lock_queue_start(&self.queue_start_lock);
            let store = lock_store(&self.store);
            if store.active_run(&session)?.is_some() {
                None
            } else {
                self.mark_in_flight(&session);
                let created = store.create_run(chat_id, &session, Some(&prompt_id), self.now());
                match created {
                    Ok(run) => Some(run),
                    Err(StoreError::ActiveRunExists { .. }) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        None
                    }
                    Err(error) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        return Err(error.into());
                    }
                }
            }
        };
        let Some(run) = created_run else {
            drop(prepared);
            return self
                .handle_busy_prompt(
                    chat_id,
                    accepted.from_id(),
                    &session,
                    caption,
                    stored_attachments,
                )
                .await;
        };

        let prompt_bytes = prepared.bytes;
        let prompt_chars = prepared.chars;
        let prompt_truncated = prepared.truncated;
        let mode = self.chat_mode(chat_id)?;
        let request = build_pdf_prompt_request(prompt_id, caption, &prepared, mode);
        drop(prepared);
        let result = self.opencode.prompt(&session, &request).await;
        match result {
            Ok(_) => {
                self.clear_in_flight(&session);
                tracing::info!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    mime = PDF_MIME,
                    bytes = prompt_bytes,
                    chars = prompt_chars,
                    truncated = prompt_truncated,
                    "pdf prompt accepted by OpenCode"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    error_kind = opencode_error_kind(&error),
                    status = opencode_error_http_status(&error),
                    "OpenCode pdf prompt failed; run will not be retried automatically"
                );
                self.stop_streaming(run.id).await;
                let transition = self.transition_run(run.id, RunStatus::Failed);
                self.clear_in_flight(&session);
                transition?;
                self.reply(chat_id, PROMPT_FAILED_REPLY).await
            }
        }
    }

    async fn handle_voice_prompt(
        self: &Arc<Self>,
        accepted: &AcceptedUpdate,
        voice: VoiceAttachment,
    ) -> Result<(), RuntimeError> {
        let chat_id = accepted.chat_id();
        let Some(model) = self.voice_transcription_model.clone() else {
            tracing::info!(
                chat_id,
                "voice message refused: voice transcription is not enabled"
            );
            return self.reply(chat_id, VOICE_NOT_ENABLED_REPLY).await;
        };
        if let Some(reply) = voice_metadata_refusal(&voice) {
            tracing::info!(
                chat_id,
                "voice attachment metadata refused without download"
            );
            return self.reply(chat_id, reply).await;
        }
        let caption = accepted.text().unwrap_or("");
        let stored_attachments = vec![MediaAttachment::Voice(voice.clone())];
        let existing_session = { lock_store(&self.store).get_session(chat_id)? };
        if let Some(session) = existing_session.as_deref() {
            let busy_before_download = {
                let store = lock_store(&self.store);
                store.active_run(session)?.is_some()
            };
            if busy_before_download {
                return self
                    .handle_busy_prompt(
                        chat_id,
                        accepted.from_id(),
                        session,
                        caption,
                        stored_attachments,
                    )
                    .await;
            }
        }

        let Some((_project_name, project_path)) = self.current_project(chat_id)? else {
            tracing::warn!(
                chat_id,
                "voice transcription refused: no trusted project for model validation"
            );
            return self.reply(chat_id, VOICE_NOT_AVAILABLE_REPLY).await;
        };
        if !self
            .opencode
            .validate_transcription_model(&project_path, &model)
            .await
        {
            tracing::warn!(
                chat_id,
                "voice transcription refused: configured model is unavailable or lacks audio capability"
            );
            return self.reply(chat_id, VOICE_NOT_AVAILABLE_REPLY).await;
        }

        // Download and validate Ogg/Opus bytes, then transcribe once, all
        // before creating a session or run so failures leave no orphan state.
        let audio = match self.prepare_voice_audio(chat_id, &voice).await {
            VoiceAudioPreparation::Ready(audio) => audio,
            VoiceAudioPreparation::Refused(reply) => return self.reply(chat_id, reply).await,
        };
        let prepared = match self
            .transcribe_voice(chat_id, &model, voice.duration_secs, &audio.bytes)
            .await
        {
            Ok(prepared) => prepared,
            Err(reply) => return self.reply(chat_id, reply).await,
        };
        drop(audio);

        let session = match existing_session {
            Some(session) => session,
            None => {
                if self.chat_mode(chat_id)? == ChatMode::Bridge {
                    return self.reply(chat_id, BRIDGE_NO_SESSION_REPLY).await;
                }
                match self.ensure_new_session(chat_id).await? {
                    Some(session) => session,
                    None => return self.reply(chat_id, PROMPT_SESSION_FAILED_REPLY).await,
                }
            }
        };

        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        let created_run = {
            let _start_guard = lock_queue_start(&self.queue_start_lock);
            let store = lock_store(&self.store);
            if store.active_run(&session)?.is_some() {
                None
            } else {
                self.mark_in_flight(&session);
                let created = store.create_run(chat_id, &session, Some(&prompt_id), self.now());
                match created {
                    Ok(run) => Some(run),
                    Err(StoreError::ActiveRunExists { .. }) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        None
                    }
                    Err(error) => {
                        drop(store);
                        self.clear_in_flight(&session);
                        return Err(error.into());
                    }
                }
            }
        };
        let Some(run) = created_run else {
            drop(prepared);
            return self
                .handle_busy_prompt(
                    chat_id,
                    accepted.from_id(),
                    &session,
                    caption,
                    stored_attachments,
                )
                .await;
        };

        let prompt_bytes = prepared.bytes;
        let prompt_chars = prepared.chars;
        let prompt_duration_secs = prepared.duration_secs;
        let mode = self.chat_mode(chat_id)?;
        let request = build_voice_prompt_request(prompt_id, prepared.transcript, mode);
        let result = self.opencode.prompt(&session, &request).await;
        match result {
            Ok(_) => {
                self.clear_in_flight(&session);
                tracing::info!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    mime = VOICE_MIME,
                    bytes = prompt_bytes,
                    duration_secs = prompt_duration_secs,
                    chars = prompt_chars,
                    "voice prompt accepted by OpenCode"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    run_id = run.id,
                    session_id = %session,
                    error_kind = opencode_error_kind(&error),
                    status = opencode_error_http_status(&error),
                    "OpenCode voice prompt failed; run will not be retried automatically"
                );
                self.stop_streaming(run.id).await;
                let transition = self.transition_run(run.id, RunStatus::Failed);
                self.clear_in_flight(&session);
                transition?;
                self.reply(chat_id, PROMPT_FAILED_REPLY).await
            }
        }
    }

    async fn prepare_voice_audio(
        &self,
        chat_id: i64,
        voice: &VoiceAttachment,
    ) -> VoiceAudioPreparation {
        if let Some(reply) = voice_metadata_refusal(voice) {
            tracing::info!(
                chat_id,
                "voice attachment metadata exceeds limits; refusing without download"
            );
            return VoiceAudioPreparation::Refused(reply);
        }
        let file = match self.telegram.get_file(&voice.file_id).await {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    error_kind = telegram_error_kind(&error),
                    "voice getFile failed"
                );
                return VoiceAudioPreparation::Refused(VOICE_DOWNLOAD_FAILED_REPLY);
            }
        };
        if file
            .file_size()
            .is_some_and(|size| size > MAX_VOICE_ATTACHMENT_BYTES)
        {
            tracing::info!(
                chat_id,
                mime = VOICE_MIME,
                duration_secs = voice.duration_secs,
                "voice getFile reports an oversized file; refusing without download"
            );
            return VoiceAudioPreparation::Refused(VOICE_TOO_LARGE_REPLY);
        }
        let bytes = match self
            .telegram
            .download_file_bytes_capped(file.file_path(), MAX_VOICE_ATTACHMENT_BYTES)
            .await
        {
            Ok(bytes) => bytes,
            Err(TelegramError::FileTooLarge) => {
                tracing::warn!(
                    chat_id,
                    error_kind = "file_too_large",
                    "voice download exceeded size limit"
                );
                return VoiceAudioPreparation::Refused(VOICE_TOO_LARGE_REPLY);
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    error_kind = telegram_error_kind(&error),
                    "voice download failed"
                );
                return VoiceAudioPreparation::Refused(VOICE_DOWNLOAD_FAILED_REPLY);
            }
        };
        let byte_len = bytes.len();
        if u64::try_from(byte_len).unwrap_or(u64::MAX) > MAX_VOICE_ATTACHMENT_BYTES {
            tracing::warn!(
                chat_id,
                mime = VOICE_MIME,
                duration_secs = voice.duration_secs,
                bytes = byte_len,
                "downloaded voice exceeds size limit"
            );
            return VoiceAudioPreparation::Refused(VOICE_TOO_LARGE_REPLY);
        }
        if byte_len == 0 || !VoiceAttachment::matches_magic(&bytes) {
            tracing::warn!(
                chat_id,
                mime = VOICE_MIME,
                duration_secs = voice.duration_secs,
                bytes = byte_len,
                "downloaded voice failed magic validation"
            );
            return VoiceAudioPreparation::Refused(VOICE_INVALID_REPLY);
        }
        tracing::info!(
            chat_id,
            mime = VOICE_MIME,
            bytes = byte_len,
            duration_secs = voice.duration_secs,
            "voice attachment downloaded and validated"
        );
        VoiceAudioPreparation::Ready(PreparedVoiceAudio { bytes })
    }

    async fn transcribe_voice(
        &self,
        chat_id: i64,
        model: &ModelRef,
        duration_secs: u32,
        bytes: &[u8],
    ) -> Result<PreparedVoice, &'static str> {
        let transcript = match self.opencode.transcribe_audio(model, bytes).await {
            Ok(transcript) => transcript,
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    error_kind = opencode_error_kind(&error),
                    status = opencode_error_http_status(&error),
                    "voice transcription failed; refusing without prompt or retry"
                );
                return Err(VOICE_TRANSCRIPTION_FAILED_REPLY);
            }
        };
        let trimmed = transcript.trim();
        if trimmed.is_empty() {
            tracing::warn!(
                chat_id,
                error_kind = "empty_transcript",
                "voice transcription returned empty text; refusing without prompt or retry"
            );
            return Err(VOICE_TRANSCRIPTION_FAILED_REPLY);
        }
        let chars = trimmed.chars().count();
        if chars > MAX_TRANSCRIPT_CHARS {
            tracing::warn!(
                chat_id,
                error_kind = "transcript_too_long",
                chars,
                "voice transcription exceeded character limit; refusing without prompt or retry"
            );
            return Err(VOICE_TRANSCRIPTION_FAILED_REPLY);
        }
        tracing::info!(
            chat_id,
            mime = VOICE_MIME,
            bytes = bytes.len(),
            duration_secs,
            chars,
            "voice message transcribed"
        );
        Ok(PreparedVoice {
            transcript: trimmed.to_owned(),
            bytes: bytes.len(),
            duration_secs,
            chars,
        })
    }

    async fn prepare_pdf_prompt(&self, chat_id: i64, pdf: &PdfAttachment) -> PdfPreparation {
        if let Some(reply) = pdf_metadata_refusal(pdf) {
            tracing::info!(
                chat_id,
                "pdf attachment metadata exceeds limits; refusing without download"
            );
            return PdfPreparation::Refused(reply);
        }
        let file = match self.telegram.get_file(&pdf.file_id).await {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    error_kind = telegram_error_kind(&error),
                    "pdf getFile failed"
                );
                return PdfPreparation::Refused(PDF_DOWNLOAD_FAILED_REPLY);
            }
        };
        if file
            .file_size()
            .is_some_and(|size| size > MAX_PDF_ATTACHMENT_BYTES)
        {
            tracing::info!(
                chat_id,
                mime = PDF_MIME,
                "pdf getFile reports an oversized file; refusing without download"
            );
            return PdfPreparation::Refused(PDF_TOO_LARGE_REPLY);
        }
        let bytes = match self
            .telegram
            .download_file_bytes_capped(file.file_path(), MAX_PDF_ATTACHMENT_BYTES)
            .await
        {
            Ok(bytes) => bytes,
            Err(TelegramError::FileTooLarge) => {
                tracing::warn!(
                    chat_id,
                    error_kind = "file_too_large",
                    "pdf download exceeded size limit"
                );
                return PdfPreparation::Refused(PDF_TOO_LARGE_REPLY);
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    error_kind = telegram_error_kind(&error),
                    "pdf download failed"
                );
                return PdfPreparation::Refused(PDF_DOWNLOAD_FAILED_REPLY);
            }
        };
        let byte_len = bytes.len();
        if u64::try_from(byte_len).unwrap_or(u64::MAX) > MAX_PDF_ATTACHMENT_BYTES {
            tracing::warn!(
                chat_id,
                mime = PDF_MIME,
                bytes = byte_len,
                "downloaded pdf exceeds size limit"
            );
            return PdfPreparation::Refused(PDF_TOO_LARGE_REPLY);
        }
        if byte_len == 0 || !PdfAttachment::matches_magic(&bytes) {
            tracing::warn!(
                chat_id,
                mime = PDF_MIME,
                bytes = byte_len,
                "downloaded pdf failed magic validation"
            );
            return PdfPreparation::Refused(PDF_INVALID_REPLY);
        }
        let extractor = Arc::clone(&self.pdf_extractor);
        let extraction = match tokio::task::spawn_blocking(move || extractor.extract(&bytes)).await
        {
            Ok(Ok(extraction)) => extraction,
            Ok(Err(error)) => {
                tracing::warn!(
                    chat_id,
                    error_kind = error.kind(),
                    "pdf text extraction failed"
                );
                return PdfPreparation::Refused(PDF_EXTRACTION_FAILED_REPLY);
            }
            Err(_) => {
                tracing::warn!(
                    chat_id,
                    error_kind = "extract_task",
                    "pdf text extraction task failed"
                );
                return PdfPreparation::Refused(PDF_EXTRACTION_FAILED_REPLY);
            }
        };
        if extraction.text.trim().is_empty() {
            tracing::warn!(
                chat_id,
                error_kind = "empty_output",
                "pdf text extraction produced no readable text"
            );
            return PdfPreparation::Refused(PDF_EXTRACTION_FAILED_REPLY);
        }
        tracing::info!(
            chat_id,
            mime = PDF_MIME,
            bytes = byte_len,
            chars = extraction.chars,
            truncated = extraction.truncated,
            "pdf attachment downloaded and validated"
        );
        PdfPreparation::Ready(PreparedPdf {
            text: extraction.text,
            chars: extraction.chars,
            truncated: extraction.truncated,
            bytes: byte_len,
        })
    }

    async fn prepare_media_prompt(
        &self,
        chat_id: i64,
        images: &[ImageAttachment],
        is_album: bool,
    ) -> MediaPreparation {
        if let Some(reply) = media_metadata_refusal(images, is_album) {
            tracing::info!(
                chat_id,
                images = images.len(),
                album = is_album,
                "media attachment exceeds metadata limits; refusing without download"
            );
            return MediaPreparation::Refused(reply);
        }
        let mut files = Vec::with_capacity(images.len());
        let mut reported_total: u64 = 0;
        for attachment in images {
            let file = match self.telegram.get_file(&attachment.file_id).await {
                Ok(file) => file,
                Err(error) => {
                    if is_album {
                        tracing::warn!(
                            chat_id,
                            error_kind = telegram_error_kind(&error),
                            "album image getFile failed"
                        );
                    } else {
                        tracing::warn!(
                            chat_id,
                            error_kind = telegram_error_kind(&error),
                            "image getFile failed"
                        );
                    }
                    return MediaPreparation::Refused(IMAGE_DOWNLOAD_FAILED_REPLY);
                }
            };
            if file
                .file_size()
                .is_some_and(|size| size > MAX_IMAGE_ATTACHMENT_BYTES)
            {
                tracing::info!(
                    chat_id,
                    mime = attachment.mime.as_str(),
                    album = is_album,
                    "image getFile reports an oversized file; refusing without download"
                );
                return MediaPreparation::Refused(if is_album {
                    ALBUM_TOO_LARGE_REPLY
                } else {
                    IMAGE_TOO_LARGE_REPLY
                });
            }
            let reported = file
                .file_size()
                .or(attachment.file_size)
                .unwrap_or_default();
            if is_album {
                reported_total = reported_total.saturating_add(reported);
                if reported_total > MAX_ALBUM_BYTES {
                    tracing::info!(
                        chat_id,
                        images = images.len(),
                        "album reported size exceeds total limit; refusing without download"
                    );
                    return MediaPreparation::Refused(ALBUM_TOO_LARGE_REPLY);
                }
            }
            files.push(file);
        }

        let mut prepared = Vec::with_capacity(images.len());
        let mut total_bytes: u64 = 0;
        for (attachment, file) in images.iter().zip(files.iter()) {
            let remaining = MAX_ALBUM_BYTES.saturating_sub(total_bytes);
            if is_album && remaining == 0 {
                tracing::warn!(
                    chat_id,
                    images = images.len(),
                    "album reached total size limit before remaining items; refusing"
                );
                return MediaPreparation::Refused(ALBUM_TOO_LARGE_REPLY);
            }
            let cap = if is_album {
                remaining.min(MAX_IMAGE_ATTACHMENT_BYTES)
            } else {
                MAX_IMAGE_ATTACHMENT_BYTES
            };
            let bytes = match self
                .telegram
                .download_file_bytes_capped(file.file_path(), cap)
                .await
            {
                Ok(bytes) => bytes,
                Err(TelegramError::FileTooLarge) => {
                    tracing::warn!(
                        chat_id,
                        error_kind = "file_too_large",
                        album = is_album,
                        "image download exceeded size limit"
                    );
                    return MediaPreparation::Refused(if is_album {
                        ALBUM_TOO_LARGE_REPLY
                    } else {
                        IMAGE_TOO_LARGE_REPLY
                    });
                }
                Err(error) => {
                    if is_album {
                        tracing::warn!(
                            chat_id,
                            error_kind = telegram_error_kind(&error),
                            "album image download failed"
                        );
                    } else {
                        tracing::warn!(
                            chat_id,
                            error_kind = telegram_error_kind(&error),
                            "image download failed"
                        );
                    }
                    return MediaPreparation::Refused(IMAGE_DOWNLOAD_FAILED_REPLY);
                }
            };
            let byte_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
            if byte_len > MAX_IMAGE_ATTACHMENT_BYTES {
                tracing::warn!(
                    chat_id,
                    mime = attachment.mime.as_str(),
                    album = is_album,
                    "downloaded image exceeds size limit"
                );
                return MediaPreparation::Refused(if is_album {
                    ALBUM_TOO_LARGE_REPLY
                } else {
                    IMAGE_TOO_LARGE_REPLY
                });
            }
            total_bytes = total_bytes.saturating_add(byte_len);
            if is_album && total_bytes > MAX_ALBUM_BYTES {
                tracing::warn!(
                    chat_id,
                    images = images.len(),
                    "downloaded album exceeds total size limit"
                );
                return MediaPreparation::Refused(ALBUM_TOO_LARGE_REPLY);
            }
            let Some(magic_mime) = ImageMime::from_magic(&bytes) else {
                tracing::warn!(
                    chat_id,
                    expected_mime = attachment.mime.as_str(),
                    album = is_album,
                    "downloaded image failed magic validation"
                );
                return MediaPreparation::Refused(IMAGE_INVALID_REPLY);
            };
            if magic_mime != attachment.mime {
                tracing::warn!(
                    chat_id,
                    expected_mime = attachment.mime.as_str(),
                    actual_mime = magic_mime.as_str(),
                    album = is_album,
                    "downloaded image MIME does not match metadata"
                );
                return MediaPreparation::Refused(IMAGE_INVALID_REPLY);
            }
            prepared.push(PreparedImage {
                mime: magic_mime,
                bytes,
            });
        }
        if is_album {
            tracing::info!(
                chat_id,
                images = prepared.len(),
                bytes = total_bytes,
                "album images downloaded and validated"
            );
        } else if let Some(image) = prepared.first() {
            tracing::info!(
                chat_id,
                mime = image.mime.as_str(),
                bytes = image.bytes.len(),
                "image attachment downloaded and validated"
            );
        }
        MediaPreparation::Ready(PreparedMedia {
            images: prepared,
            is_album,
        })
    }

    async fn handle_busy_prompt(
        &self,
        chat_id: i64,
        from_id: u64,
        session_id: &str,
        text: &str,
        attachments: Vec<MediaAttachment>,
    ) -> Result<(), RuntimeError> {
        let now = self.now();
        let key = Uuid::new_v4().simple().to_string();
        let queue_data = CallbackAction::Queue
            .callback_data(&key)
            .map_err(|_| StoreError::InvalidData("invalid generated callback key"))?;
        let interrupt_data = CallbackAction::InterruptAndSend
            .callback_data(&key)
            .map_err(|_| StoreError::InvalidData("invalid generated callback key"))?;
        let pending = NewPendingAction {
            key: key.clone(),
            kind: PENDING_ACTION_KIND_BUSY_CHOICE.to_owned(),
            chat_id,
            from_id,
            session_id: Some(session_id.to_owned()),
            prompt_text: text.to_owned(),
            message_id: None,
            permission: None,
            form_id: None,
            attachments,
            created_at: now,
            expires_at: now.saturating_add(self.confirmation_ttl_secs),
        };
        let created = lock_store(&self.store).create_pending_action(&pending)?;

        let buttons = vec![
            vec![InlineButton::new(QUEUE_BUTTON_TEXT, queue_data)],
            vec![InlineButton::new(INTERRUPT_BUTTON_TEXT, interrupt_data)],
        ];
        match self
            .telegram
            .send_message_with_keyboard(chat_id, BUSY_SESSION_REPLY, &buttons)
            .await
        {
            Ok(message_id) => {
                if let Err(error) =
                    lock_store(&self.store).set_pending_action_message_id(&created.key, message_id)
                {
                    tracing::warn!(
                        chat_id,
                        session_id,
                        error = %error,
                        "failed to persist busy choice message id"
                    );
                }
                tracing::info!(
                    chat_id,
                    session_id,
                    "busy prompt saved; queue/interrupt buttons sent"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id,
                    error = %error,
                    "failed to send busy choice buttons; pending action left to expire"
                );
                Err(error.into())
            }
        }
    }

    /// Handles one admitted callback query whose pending action is validated
    /// by the caller's ingress admission.
    ///
    /// The pending action is atomically consumed at most once and must match
    /// the callback's user and chat and the action prefix's expected kind.
    /// Unknown, already-used, wrong-user, wrong-kind, and expired keys never
    /// execute an action; they receive a generic unavailable callback answer
    /// (best effort). Callback answer failures are logged and never fail the
    /// polling loop.
    pub async fn handle_callback(
        self: &Arc<Self>,
        accepted: impl std::borrow::Borrow<AcceptedCallback>,
    ) -> Result<(), RuntimeError> {
        let result = self.handle_callback_inner(accepted).await;
        #[cfg(test)]
        self.auto_drain_outbox().await;
        result
    }

    async fn handle_callback_inner(
        self: &Arc<Self>,
        accepted: impl std::borrow::Borrow<AcceptedCallback>,
    ) -> Result<(), RuntimeError> {
        let accepted = accepted.borrow();
        let now = self.now();
        if accepted.action().is_form() {
            return self.handle_form_callback(accepted, now).await;
        }
        let Some(expected_kind) = expected_kind_for_callback(accepted.action()) else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "callback action has no pending action kind"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let taken = {
            let store = lock_store(&self.store);
            store.take_pending_action_for_kind(
                accepted.key(),
                accepted.from_id(),
                accepted.chat_id(),
                now,
                expected_kind,
            )?
        };
        match taken {
            TakePendingAction::NotFoundOrUnauthorized => {
                tracing::debug!(
                    chat_id = accepted.chat_id(),
                    "callback action unavailable (missing, used, or unauthorized)"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            TakePendingAction::Expired => {
                tracing::info!(chat_id = accepted.chat_id(), "callback action expired");
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            TakePendingAction::Taken(action) => {
                self.handle_taken_callback(accepted, *action, now).await
            }
        }
    }

    async fn handle_taken_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        match action.kind.as_str() {
            PENDING_ACTION_KIND_BUSY_CHOICE => {
                self.handle_busy_choice_callback(accepted, action, now)
                    .await
            }
            PENDING_ACTION_KIND_PERMISSION_CHOICE => {
                self.abort_expiry_task(&action.key);
                self.handle_permission_choice_callback(accepted, action, now)
                    .await
            }
            PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM => {
                self.abort_expiry_task(&action.key);
                self.handle_permission_always_confirm_callback(accepted, action, now)
                    .await
            }
            PENDING_ACTION_KIND_STALE_MESSAGE => {
                self.handle_stale_message_callback(accepted, action, now)
                    .await
            }
            _ => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    kind = %action.kind,
                    "unsupported pending action kind consumed by callback; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_stale_message_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let message_id = action.message_id.or(accepted.message_id());
        match accepted.action() {
            CallbackAction::StaleMessageConfirm => {
                self.clear_keyboard_best_effort(action.chat_id, message_id)
                    .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_STALE_CONFIRMED_REPLY,
                )
                .await;
                let update = MessageUpdate {
                    update_id: 0,
                    message_id: None,
                    media_group_id: None,
                    from_id: Some(action.from_id),
                    chat_id: action.chat_id,
                    chat_kind: ChatKind::Private,
                    text: if action.prompt_text.is_empty() {
                        None
                    } else {
                        Some(action.prompt_text)
                    },
                    message_date: now,
                    attachment: message_attachment_from_metadata(&action.attachments),
                };
                let Admission::Accepted(replayed) = admit_update(&update, &[action.from_id]) else {
                    tracing::warn!(
                        chat_id = action.chat_id,
                        "confirmed stale message could not be reconstructed; ignoring"
                    );
                    return Ok(());
                };
                tracing::info!(
                    chat_id = action.chat_id,
                    "confirmed stale message dispatched through fresh path"
                );
                self.handle_fresh_update(&replayed).await
            }
            CallbackAction::StaleMessageDiscard => {
                self.clear_keyboard_best_effort(action.chat_id, message_id)
                    .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_STALE_DISCARDED_REPLY,
                )
                .await;
                tracing::info!(chat_id = action.chat_id, "stale message discarded");
                Ok(())
            }
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-stale callback action matched stale pending action; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_busy_choice_callback(
        &self,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
        else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "busy pending action has no session; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let session_id = session_id.to_owned();
        let chat_id = action.chat_id;
        let message_id = action.message_id;
        let prompt_id = format!("msg_{}", Uuid::new_v4().simple());
        match accepted.action() {
            CallbackAction::Queue => {
                self.enqueue_queued_prompt(
                    chat_id,
                    &session_id,
                    action.prompt_text,
                    prompt_id,
                    QUEUE_PRIORITY,
                    now,
                    action.attachments,
                )?;
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    priority = QUEUE_PRIORITY,
                    "prompt queued from busy callback"
                );
                self.clear_keyboard_best_effort(chat_id, message_id).await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_QUEUED_REPLY,
                )
                .await;
                self.start_next_queued_if_idle(&session_id).await
            }
            CallbackAction::InterruptAndSend => {
                let active_run_id = {
                    lock_store(&self.store)
                        .active_run(&session_id)?
                        .map(|run| run.id)
                };
                let reply = if let Some(active_run_id) = active_run_id {
                    match self.opencode.interrupt(&session_id, false).await {
                        Ok(_) => {
                            self.stop_streaming(active_run_id).await;
                            tracing::info!(
                                chat_id,
                                session_id = %session_id,
                                "OpenCode interrupt requested from busy callback"
                            );
                            CALLBACK_INTERRUPTING_REPLY
                        }
                        Err(error) => {
                            tracing::warn!(
                                chat_id,
                                session_id = %session_id,
                                error = %error,
                                "OpenCode interrupt failed from busy callback; prompt stays queued"
                            );
                            CALLBACK_INTERRUPT_FAILED_REPLY
                        }
                    }
                } else {
                    CALLBACK_INTERRUPT_IDLE_REPLY
                };
                self.enqueue_queued_prompt(
                    chat_id,
                    &session_id,
                    action.prompt_text,
                    prompt_id,
                    INTERRUPT_AND_SEND_PRIORITY,
                    now,
                    action.attachments,
                )?;
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    priority = INTERRUPT_AND_SEND_PRIORITY,
                    "interrupt-and-send prompt queued from busy callback"
                );
                self.clear_keyboard_best_effort(chat_id, message_id).await;
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                self.start_next_queued_if_idle(&session_id).await
            }
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-busy callback action matched busy pending action; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_permission_choice_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let Some(permission) = action.permission.clone() else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "permission pending action has no permission context; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
            .map(str::to_owned)
        else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "permission pending action has no session; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let own_message_id = action.message_id.or(accepted.message_id());
        match accepted.action() {
            CallbackAction::PermissionOnce => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission once callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_ONCE_ALLOWED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            CallbackAction::PermissionDeny => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission deny callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let siblings = self
                    .invalidate_session_permission_actions(&session_id, now)
                    .await;
                self.clear_keyboards_for_actions(&siblings).await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_DENIED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            CallbackAction::PermissionAlways => {
                self.handle_permission_always_preview(
                    accepted,
                    action.chat_id,
                    action.from_id,
                    permission,
                    session_id,
                    own_message_id,
                    now,
                )
                .await
            }
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-choice callback action matched permission action; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn handle_permission_always_preview(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        chat_id: i64,
        from_id: u64,
        permission: PendingPermission,
        session_id: String,
        own_message_id: Option<i64>,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let rendered = render_permission_rule_message(&permission);
        let long = permission_message_too_long(&rendered);
        let confirm_key = Uuid::new_v4().simple().to_string();
        if long {
            let filename = format!(
                "{PERMISSION_RULE_DOCUMENT_PREFIX}{}.txt",
                &confirm_key[..12]
            );
            if let Err(error) = self
                .telegram
                .send_document(
                    chat_id,
                    &filename,
                    rendered.plain.as_bytes(),
                    Some(PERMISSION_RULE_DOCUMENT_CAPTION),
                    None,
                )
                .await
            {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "failed to deliver Always rule document; denying permission"
                );
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.deny_permission_and_clear_session(
                    &session_id,
                    &permission.request_id,
                    chat_id,
                    PERMISSION_RULE_DOCUMENT_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_DOCUMENT_FAILED_REPLY,
                )
                .await;
                return Ok(());
            }
        }

        let pending = NewPendingAction {
            key: confirm_key.clone(),
            kind: PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM.to_owned(),
            chat_id,
            from_id,
            session_id: Some(session_id.clone()),
            prompt_text: String::new(),
            message_id: None,
            permission: Some(permission.clone()),
            form_id: None,
            attachments: Vec::new(),
            created_at: now,
            expires_at: now.saturating_add(self.confirmation_ttl_secs),
        };
        let created = { lock_store(&self.store).create_pending_action(&pending) };
        match created {
            Ok(_) => {}
            Err(StoreError::PendingActionExists) => {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    "Always confirmation already exists; ignoring duplicate"
                );
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                return Ok(());
            }
            Err(error) => {
                tracing::error!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "failed to persist Always confirmation; denying permission"
                );
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.deny_permission_and_clear_session(
                    &session_id,
                    &permission.request_id,
                    chat_id,
                    PERMISSION_RULE_DELIVERY_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_FAILED_REPLY,
                )
                .await;
                return Ok(());
            }
        }
        self.schedule_permission_expiry(&confirm_key, pending.expires_at);

        let confirm_data =
            permission_callback_data(CallbackAction::PermissionAlwaysConfirm, &confirm_key)?;
        let deny_data =
            permission_callback_data(CallbackAction::PermissionAlwaysDeny, &confirm_key)?;
        let buttons = vec![vec![
            InlineButton::new(PERMISSION_CONFIRM_ALWAYS_BUTTON_TEXT, confirm_data),
            InlineButton::new(PERMISSION_CONFIRM_DENY_BUTTON_TEXT, deny_data),
        ]];
        let send_result = if long {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    PERMISSION_RULE_DOCUMENT_PROMPT,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        } else {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    &rendered.html,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        };
        match send_result {
            Ok(message_id) => {
                if let Err(error) =
                    lock_store(&self.store).set_pending_action_message_id(&confirm_key, message_id)
                {
                    tracing::warn!(
                        chat_id,
                        session_id = %session_id,
                        error = %error,
                        "failed to persist Always confirmation message id"
                    );
                }
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_ALWAYS_CONFIRM_REPLY,
                )
                .await;
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "failed to send Always confirmation buttons; denying permission"
                );
                self.abort_expiry_task(&confirm_key);
                self.clear_keyboard_best_effort(chat_id, own_message_id)
                    .await;
                self.deny_permission_and_clear_session(
                    &session_id,
                    &permission.request_id,
                    chat_id,
                    PERMISSION_RULE_DELIVERY_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_PERMISSION_FAILED_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_permission_always_confirm_callback(
        &self,
        accepted: &AcceptedCallback,
        action: PendingAction,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let Some(permission) = action.permission.as_ref() else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "Always confirmation pending action has no permission context; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
            .map(str::to_owned)
        else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "Always confirmation pending action has no session; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let own_message_id = action.message_id.or(accepted.message_id());
        match accepted.action() {
            CallbackAction::PermissionAlwaysConfirm => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission always confirm callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_ALWAYS_ALLOWED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            CallbackAction::PermissionAlwaysDeny => {
                let Some(decision) = permission_decision_for_action(accepted.action()) else {
                    self.answer_callback_best_effort(
                        accepted.callback_query_id(),
                        CALLBACK_UNAVAILABLE_REPLY,
                    )
                    .await;
                    return Ok(());
                };
                let delivered = self
                    .reply_permission_logged(
                        &session_id,
                        &permission.request_id,
                        decision,
                        "permission always deny callback",
                    )
                    .await;
                self.clear_keyboard_best_effort(action.chat_id, own_message_id)
                    .await;
                let siblings = self
                    .invalidate_session_permission_actions(&session_id, now)
                    .await;
                self.clear_keyboards_for_actions(&siblings).await;
                let reply = if delivered {
                    CALLBACK_PERMISSION_DENIED_REPLY
                } else {
                    CALLBACK_PERMISSION_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-confirmation callback action matched Always confirmation; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn reply_permission_logged(
        &self,
        session_id: &str,
        request_id: &str,
        decision: PermissionDecision,
        context: &'static str,
    ) -> bool {
        match self
            .opencode
            .reply_permission(session_id, request_id, decision)
            .await
        {
            Ok(()) => {
                tracing::info!(
                    session_id,
                    decision = decision.as_str(),
                    context,
                    "OpenCode permission decision delivered"
                );
                true
            }
            Err(error) => {
                tracing::warn!(
                    session_id,
                    decision = decision.as_str(),
                    context,
                    error = %error,
                    "OpenCode permission decision failed; not retrying"
                );
                false
            }
        }
    }

    async fn invalidate_session_permission_actions(
        &self,
        session_id: &str,
        now: i64,
    ) -> Vec<PendingAction> {
        match lock_store(&self.store).invalidate_pending_permissions_for_session(session_id, now) {
            Ok(actions) => {
                self.abort_expiry_tasks_for_actions(&actions);
                actions
            }
            Err(error) => {
                tracing::warn!(
                    session_id,
                    error = %error,
                    "failed to invalidate pending permission actions for session"
                );
                Vec::new()
            }
        }
    }

    async fn clear_keyboard_best_effort(&self, chat_id: i64, message_id: Option<i64>) {
        let Some(message_id) = message_id.filter(|message_id| *message_id > 0) else {
            return;
        };
        if let Err(error) = self
            .telegram
            .edit_message_reply_markup(chat_id, message_id)
            .await
        {
            tracing::warn!(
                chat_id,
                message_id,
                error = %error,
                "failed to remove Telegram inline keyboard; continuing"
            );
        }
    }

    async fn clear_keyboards_for_actions(&self, actions: &[PendingAction]) {
        for action in actions {
            self.clear_keyboard_best_effort(action.chat_id, action.message_id)
                .await;
        }
    }

    async fn send_notice_best_effort(&self, chat_id: i64, text: &str) {
        if let Err(error) = self.send_text(chat_id, text).await {
            tracing::warn!(
                chat_id,
                error = %error,
                "failed to send Telegram notice"
            );
        }
    }

    async fn deny_permission_and_clear_session(
        &self,
        session_id: &str,
        request_id: &str,
        chat_id: i64,
        notice: &str,
        now: i64,
    ) {
        let delivered = self
            .reply_permission_logged(
                session_id,
                request_id,
                PermissionDecision::Reject,
                "fail-closed permission deny",
            )
            .await;
        let siblings = self
            .invalidate_session_permission_actions(session_id, now)
            .await;
        self.clear_keyboards_for_actions(&siblings).await;
        if !delivered {
            tracing::warn!(
                chat_id,
                session_id,
                "fail-closed permission deny could not be delivered to OpenCode"
            );
        }
        self.send_notice_best_effort(chat_id, notice).await;
    }

    async fn clear_session_permission_actions(&self, session_id: &str) {
        let actions = self
            .invalidate_session_permission_actions(session_id, self.now())
            .await;
        self.clear_keyboards_for_actions(&actions).await;
    }

    async fn handle_expired_permission_action(
        &self,
        action: PendingAction,
        preclaimed_siblings: Vec<PendingAction>,
    ) {
        self.abort_expiry_tasks_for_actions(&preclaimed_siblings);
        let Some(permission) = action.permission.as_ref() else {
            tracing::warn!(
                chat_id = action.chat_id,
                "expired permission action has no permission context; removing keyboard"
            );
            self.clear_keyboard_best_effort(action.chat_id, action.message_id)
                .await;
            self.clear_keyboards_for_actions(&preclaimed_siblings).await;
            return;
        };
        let Some(session_id) = action
            .session_id
            .as_deref()
            .filter(|session| !session.trim().is_empty())
            .map(str::to_owned)
        else {
            tracing::warn!(
                chat_id = action.chat_id,
                "expired permission action has no session; removing keyboard"
            );
            self.clear_keyboard_best_effort(action.chat_id, action.message_id)
                .await;
            self.clear_keyboards_for_actions(&preclaimed_siblings).await;
            return;
        };
        let delivered = self
            .reply_permission_logged(
                &session_id,
                &permission.request_id,
                PermissionDecision::Reject,
                "permission expiry",
            )
            .await;
        let extra_siblings = self
            .invalidate_session_permission_actions(&session_id, self.now())
            .await;
        self.clear_keyboard_best_effort(action.chat_id, action.message_id)
            .await;
        self.clear_keyboards_for_actions(&preclaimed_siblings).await;
        self.clear_keyboards_for_actions(&extra_siblings).await;
        self.send_notice_best_effort(action.chat_id, PERMISSION_EXPIRED_NOTICE)
            .await;
        tracing::info!(
            chat_id = action.chat_id,
            session_id = %session_id,
            decision_delivered = delivered,
            siblings_cleared = preclaimed_siblings.len() + extra_siblings.len(),
            "permission action expired and was denied"
        );
    }

    fn schedule_permission_expiry(self: &Arc<Self>, key: &str, expires_at: i64) {
        let mut tasks = lock_expiry_tasks(&self.expiry_tasks);
        if tasks.contains_key(key) {
            return;
        }
        let dialogue = Arc::clone(self);
        let key_owned = key.to_owned();
        let handle = tokio::spawn(async move {
            dialogue
                .run_permission_expiry_task(&key_owned, expires_at)
                .await;
        });
        tasks.insert(key.to_owned(), handle.abort_handle());
    }

    async fn run_permission_expiry_task(&self, key: &str, expires_at: i64) {
        loop {
            let now = self.now();
            if now >= expires_at {
                let claimed = { lock_store(&self.store).claim_expired_permission_action(key, now) };
                match claimed {
                    Ok(Some(claimed)) => {
                        tracing::debug!(
                            chat_id = claimed.action.chat_id,
                            "claimed expired permission action"
                        );
                        self.handle_expired_permission_action(claimed.action, claimed.siblings)
                            .await;
                        break;
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(
                            error = %error,
                            "failed to claim expired permission action"
                        );
                        break;
                    }
                }
            }
            let remaining = u64::try_from(expires_at.saturating_sub(now))
                .unwrap_or(0)
                .max(1);
            tokio::time::sleep(Duration::from_secs(remaining)).await;
        }
        lock_expiry_tasks(&self.expiry_tasks).remove(key);
    }

    fn abort_expiry_task(&self, key: &str) {
        if let Some(handle) = lock_expiry_tasks(&self.expiry_tasks).remove(key) {
            handle.abort();
        }
    }

    fn abort_expiry_tasks_for_actions(&self, actions: &[PendingAction]) {
        for action in actions {
            self.abort_expiry_task(&action.key);
        }
    }

    async fn reconcile_stale_message_actions(&self) -> Result<(), RuntimeError> {
        let actions = lock_store(&self.store).list_unconsumed_stale_message_actions()?;
        for action in actions {
            let now = self.now();
            if action.expires_at <= now {
                let claimed = {
                    lock_store(&self.store).claim_expired_stale_message_action(&action.key, now)?
                };
                if let Some(claimed) = claimed {
                    self.clear_keyboard_best_effort(claimed.chat_id, claimed.message_id)
                        .await;
                    self.send_notice_best_effort(claimed.chat_id, STALE_MESSAGE_EXPIRED_NOTICE)
                        .await;
                    tracing::info!(
                        chat_id = claimed.chat_id,
                        "expired stale message confirmation cleared"
                    );
                }
            }
        }
        Ok(())
    }

    async fn reconcile_server_confirmations(self: &Arc<Self>) -> Result<(), RuntimeError> {
        let sessions = {
            let store = lock_store(&self.store);
            let mut sessions = BTreeSet::new();
            for run in store.active_runs()? {
                sessions.insert(run.session_id);
            }
            for action in store.list_unconsumed_permission_actions()? {
                if let Some(session_id) = action.session_id {
                    sessions.insert(session_id);
                }
            }
            for form in store.list_active_forms()? {
                sessions.insert(form.session_id);
            }
            sessions
        };
        let mut sessions: Vec<String> = sessions.into_iter().collect();
        if sessions.len() > MAX_RECONCILE_CONFIRMATION_SESSIONS {
            let skipped = sessions.len() - MAX_RECONCILE_CONFIRMATION_SESSIONS;
            sessions.truncate(MAX_RECONCILE_CONFIRMATION_SESSIONS);
            tracing::warn!(
                skipped,
                "confirmation reconciliation session limit reached; skipping remaining sessions"
            );
        }
        for session_id in sessions {
            if !is_valid_session_id(&session_id) {
                tracing::warn!("confirmation reconciliation skipped invalid session id");
                continue;
            }
            let permissions = self.opencode.session_permissions(&session_id).await;
            let forms = self.opencode.session_forms(&session_id).await;
            let (permissions, forms) = match (permissions, forms) {
                (Ok(permissions), Ok(forms)) => (permissions, forms),
                (permissions, forms) => {
                    let permission_error = permissions.as_ref().err();
                    let form_error = forms.as_ref().err();
                    tracing::warn!(
                        session_id = %session_id,
                        permission_error = permission_error
                            .map(opencode_error_kind)
                            .unwrap_or("none"),
                        permission_status = permission_error.and_then(opencode_error_http_status),
                        form_error = form_error.map(opencode_error_kind).unwrap_or("none"),
                        form_status = form_error.and_then(opencode_error_http_status),
                        "OpenCode confirmation query failed; keeping existing local confirmation state"
                    );
                    continue;
                }
            };
            self.reconcile_session_permissions(&session_id, permissions)
                .await?;
            self.reconcile_session_forms(&session_id, forms).await?;
        }
        Ok(())
    }

    async fn reconcile_session_permissions(
        self: &Arc<Self>,
        session_id: &str,
        server_permissions: Vec<PermissionRequest>,
    ) -> Result<(), RuntimeError> {
        let now = self.now();
        let server_ids: HashSet<String> = server_permissions
            .iter()
            .map(|request| request.id.clone())
            .collect();
        let local_actions = {
            let store = lock_store(&self.store);
            store
                .list_unconsumed_permission_actions()?
                .into_iter()
                .filter(|action| action.session_id.as_deref() == Some(session_id))
                .collect::<Vec<_>>()
        };
        let stale_keys: Vec<String> = local_actions
            .iter()
            .filter(|action| {
                action
                    .permission
                    .as_ref()
                    .is_some_and(|permission| !server_ids.contains(&permission.request_id))
            })
            .map(|action| action.key.clone())
            .collect();
        let mut invalidated = Vec::new();
        for key in stale_keys {
            let consumed = {
                let store = lock_store(&self.store);
                store.invalidate_pending_permission_action_for_session(&key, session_id, now)?
            };
            if let Some(action) = consumed {
                invalidated.push(action);
            }
        }
        if !invalidated.is_empty() {
            self.abort_expiry_tasks_for_actions(&invalidated);
            self.clear_keyboards_for_actions(&invalidated).await;
            tracing::info!(
                session_id = %session_id,
                invalidated = invalidated.len(),
                "stale local permission actions cleared after server reconciliation"
            );
        }
        let preserved_request_ids: HashSet<String> = local_actions
            .iter()
            .filter_map(|action| action.permission.as_ref())
            .filter(|permission| server_ids.contains(&permission.request_id))
            .map(|permission| permission.request_id.clone())
            .collect();
        let mut handled_server_ids = HashSet::new();
        for request in server_permissions {
            if !handled_server_ids.insert(request.id.clone()) {
                continue;
            }
            if preserved_request_ids.contains(&request.id) {
                continue;
            }
            self.handle_permission_request(request, None).await?;
        }
        Ok(())
    }

    async fn reconcile_session_forms(
        self: &Arc<Self>,
        session_id: &str,
        server_forms: Vec<FormInfo>,
    ) -> Result<(), RuntimeError> {
        let now = self.now();
        let pending_forms: Vec<FormInfo> = server_forms
            .into_iter()
            .filter(form_info_is_pending)
            .collect();
        let server_ids: HashSet<String> =
            pending_forms.iter().map(|form| form.id.clone()).collect();
        let local_active = {
            let store = lock_store(&self.store);
            store
                .list_active_forms()?
                .into_iter()
                .filter(|form| form.session_id == session_id)
                .collect::<Vec<_>>()
        };
        let mut invalidated_forms = 0usize;
        let mut invalidated_actions = 0usize;
        for form in &local_active {
            if server_ids.contains(&form.form_id) {
                continue;
            }
            let invalidation = {
                let store = lock_store(&self.store);
                store.invalidate_pending_form_for_event(&form.form_id, session_id, false, now)?
            };
            if let Some(invalidation) = invalidation {
                invalidated_forms += 1;
                invalidated_actions += invalidation.actions.len();
                self.finish_form_invalidation(invalidation).await;
            }
        }
        if invalidated_forms > 0 {
            tracing::info!(
                session_id = %session_id,
                forms = invalidated_forms,
                actions = invalidated_actions,
                "stale local forms cleared after server reconciliation"
            );
        }
        let mut handled_server_ids = HashSet::new();
        for info in pending_forms {
            if !handled_server_ids.insert(info.id.clone()) {
                continue;
            }
            let existing = {
                let store = lock_store(&self.store);
                store.get_pending_form(&info.id)?
            };
            if existing.is_some() {
                tracing::debug!(
                    session_id = %session_id,
                    form_id = %info.id,
                    "server pending form already known locally; preserving local state"
                );
                continue;
            }
            self.handle_form_info(info).await?;
        }
        Ok(())
    }

    async fn reconcile_permission_actions(self: &Arc<Self>) -> Result<(), RuntimeError> {
        let actions = lock_store(&self.store).list_unconsumed_permission_actions()?;
        for action in actions {
            let now = self.now();
            if action.expires_at <= now {
                let claimed =
                    { lock_store(&self.store).claim_expired_permission_action(&action.key, now)? };
                if let Some(claimed) = claimed {
                    self.handle_expired_permission_action(claimed.action, claimed.siblings)
                        .await;
                }
            } else {
                self.schedule_permission_expiry(&action.key, action.expires_at);
            }
        }
        Ok(())
    }

    async fn handle_permission_asked_event(
        self: &Arc<Self>,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        let request = match decode_permission_asked(event) {
            Ok(request) => request,
            Err(error) => {
                tracing::warn!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed permission.asked event"
                );
                return Ok(());
            }
        };
        let directory = event
            .location
            .as_ref()
            .and_then(|location| location.get("directory"))
            .and_then(Value::as_str)
            .filter(|directory| !directory.trim().is_empty());
        self.handle_permission_request(request, directory).await
    }

    async fn handle_permission_request(
        self: &Arc<Self>,
        request: PermissionRequest,
        directory: Option<&str>,
    ) -> Result<(), RuntimeError> {
        if request.id.trim().is_empty() || request.session_id.trim().is_empty() {
            tracing::warn!("ignored permission request with empty identifiers");
            return Ok(());
        }
        let active_run = { lock_store(&self.store).active_run(&request.session_id)? };
        let Some(run) = active_run else {
            tracing::info!(
                session_id = %request.session_id,
                "permission request for session without an active run ignored"
            );
            return Ok(());
        };
        let chat_id = run.chat_id;
        let Ok(from_id) = u64::try_from(chat_id) else {
            tracing::warn!(
                chat_id,
                session_id = %request.session_id,
                "permission request chat is not a positive private user id; ignoring"
            );
            return Ok(());
        };
        if from_id == 0 {
            tracing::warn!(
                chat_id,
                session_id = %request.session_id,
                "permission request chat is not a positive private user id; ignoring"
            );
            return Ok(());
        }
        if lock_store(&self.store).permission_request_seen(&request.id)? {
            tracing::debug!(
                session_id = %request.session_id,
                "permission request already seen locally; ignoring duplicate"
            );
            return Ok(());
        }
        let rendered = render_permission_request_message(&request, directory);
        let long = permission_message_too_long(&rendered);
        let key = Uuid::new_v4().simple().to_string();
        let now = self.now();
        let expires_at = now.saturating_add(self.confirmation_ttl_secs);
        if long {
            let filename = format!("{PERMISSION_REQUEST_DOCUMENT_PREFIX}{}.txt", &key[..12]);
            if let Err(error) = self
                .telegram
                .send_document(
                    chat_id,
                    &filename,
                    rendered.plain.as_bytes(),
                    Some(PERMISSION_REQUEST_DOCUMENT_CAPTION),
                    None,
                )
                .await
            {
                tracing::warn!(
                    chat_id,
                    session_id = %request.session_id,
                    error = %error,
                    "failed to deliver full permission request document; denying permission"
                );
                self.deny_permission_and_clear_session(
                    &request.session_id,
                    &request.id,
                    chat_id,
                    PERMISSION_REQUEST_DOCUMENT_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                return Ok(());
            }
        }
        let pending = NewPendingAction {
            key: key.clone(),
            kind: PENDING_ACTION_KIND_PERMISSION_CHOICE.to_owned(),
            chat_id,
            from_id,
            session_id: Some(request.session_id.clone()),
            prompt_text: String::new(),
            message_id: None,
            permission: Some(PendingPermission {
                request_id: request.id.clone(),
                action: request.action.clone(),
                resources: request.resources.clone(),
                save: request.save.clone(),
            }),
            form_id: None,
            attachments: Vec::new(),
            created_at: now,
            expires_at,
        };
        match lock_store(&self.store).create_pending_action(&pending) {
            Ok(_) => {}
            Err(StoreError::PendingActionExists) => {
                tracing::debug!(
                    session_id = %request.session_id,
                    "duplicate active permission request ignored"
                );
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        }
        self.schedule_permission_expiry(&key, expires_at);

        let once_data = permission_callback_data(CallbackAction::PermissionOnce, &key)?;
        let always_data = permission_callback_data(CallbackAction::PermissionAlways, &key)?;
        let deny_data = permission_callback_data(CallbackAction::PermissionDeny, &key)?;
        let buttons = vec![
            vec![
                InlineButton::new(PERMISSION_ONCE_BUTTON_TEXT, once_data),
                InlineButton::new(PERMISSION_ALWAYS_BUTTON_TEXT, always_data),
            ],
            vec![InlineButton::new(PERMISSION_DENY_BUTTON_TEXT, deny_data)],
        ];
        let send_result = if long {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    PERMISSION_REQUEST_DOCUMENT_PROMPT,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        } else {
            self.telegram
                .send_formatted_message_with_keyboard(
                    chat_id,
                    &rendered.html,
                    FORMATTED_PARSE_MODE,
                    &buttons,
                )
                .await
        };
        match send_result {
            Ok(message_id) => {
                if let Err(error) =
                    lock_store(&self.store).set_pending_action_message_id(&key, message_id)
                {
                    tracing::warn!(
                        chat_id,
                        session_id = %request.session_id,
                        error = %error,
                        "failed to persist permission message id"
                    );
                }
                tracing::info!(
                    chat_id,
                    session_id = %request.session_id,
                    action = %request.action,
                    document = long,
                    "permission request buttons sent"
                );
                Ok(())
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id = %request.session_id,
                    error = %error,
                    "failed to send permission buttons; denying permission"
                );
                self.abort_expiry_task(&key);
                self.deny_permission_and_clear_session(
                    &request.session_id,
                    &request.id,
                    chat_id,
                    PERMISSION_REQUEST_DELIVERY_FAILED_DENIED_NOTICE,
                    now,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_permission_replied_event(
        &self,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        let replied = match decode_permission_replied(event) {
            Ok(replied) => replied,
            Err(error) => {
                tracing::warn!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed permission.replied event"
                );
                return Ok(());
            }
        };
        if replied.session_id.trim().is_empty() || replied.request_id.trim().is_empty() {
            tracing::warn!(
                kind = %event.kind,
                "ignored permission.replied event with empty identifiers"
            );
            return Ok(());
        }
        let now = self.now();
        let actions = {
            let store = lock_store(&self.store);
            if replied.reply == "reject" {
                let mut actions =
                    store.invalidate_pending_permissions_for_session(&replied.session_id, now)?;
                let extra =
                    store.invalidate_pending_permissions_for_request(&replied.request_id, now)?;
                for action in extra {
                    if !actions.iter().any(|existing| existing.key == action.key) {
                        actions.push(action);
                    }
                }
                actions
            } else {
                store.invalidate_pending_permissions_for_request(&replied.request_id, now)?
            }
        };
        self.abort_expiry_tasks_for_actions(&actions);
        self.clear_keyboards_for_actions(&actions).await;
        tracing::debug!(
            session_id = %replied.session_id,
            reply = %replied.reply,
            invalidated = actions.len(),
            "permission.replied event cleaned local actions"
        );
        Ok(())
    }

    async fn handle_form_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        now: i64,
    ) -> Result<(), RuntimeError> {
        match accepted.action() {
            CallbackAction::FormOption => self.handle_form_option_callback(accepted, now).await,
            CallbackAction::FormCancel => self.handle_form_cancel_callback(accepted, now).await,
            other => {
                tracing::warn!(
                    chat_id = accepted.chat_id(),
                    action = ?other,
                    "non-form callback action reached form handler; ignoring"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
        }
    }

    async fn handle_form_option_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let Some(option_index) = accepted.option_index() else {
            tracing::warn!(
                chat_id = accepted.chat_id(),
                "form option callback has no option index; ignoring"
            );
            self.answer_callback_best_effort(
                accepted.callback_query_id(),
                CALLBACK_UNAVAILABLE_REPLY,
            )
            .await;
            return Ok(());
        };
        let next_key = Uuid::new_v4().simple().to_string();
        let next_expires_at = now.saturating_add(self.confirmation_ttl_secs);
        let outcome = {
            let store = lock_store(&self.store);
            store.answer_form_option_by_key(
                accepted.key(),
                accepted.from_id(),
                accepted.chat_id(),
                option_index,
                &next_key,
                next_expires_at,
                now,
            )?
        };
        match outcome {
            FormOptionOutcome::Unavailable => {
                tracing::debug!(
                    chat_id = accepted.chat_id(),
                    "form option callback unavailable"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            FormOptionOutcome::Expired => {
                tracing::info!(chat_id = accepted.chat_id(), "form option callback expired");
                self.expire_form_action_best_effort(accepted.key()).await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            FormOptionOutcome::Advanced {
                form,
                consumed_actions,
                next_action_key,
            } => {
                self.clear_callback_keyboard_if_needed(accepted, &consumed_actions)
                    .await;
                let sent = self
                    .handle_form_advanced(form, consumed_actions, next_action_key, now)
                    .await?;
                let reply = if sent {
                    CALLBACK_FORM_OPTION_RECORDED_REPLY
                } else {
                    CALLBACK_FORM_NEXT_FIELD_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
            FormOptionOutcome::Submit {
                form,
                consumed_actions,
            } => {
                self.clear_callback_keyboard_if_needed(accepted, &consumed_actions)
                    .await;
                let delivered = self.handle_form_submit(form, consumed_actions, now).await?;
                let reply = if delivered {
                    CALLBACK_FORM_SUBMITTED_REPLY
                } else {
                    CALLBACK_FORM_SUBMIT_FAILED_REPLY
                };
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                Ok(())
            }
        }
    }

    async fn handle_form_cancel_callback(
        self: &Arc<Self>,
        accepted: &AcceptedCallback,
        now: i64,
    ) -> Result<(), RuntimeError> {
        let outcome = {
            let store = lock_store(&self.store);
            store.cancel_pending_form_by_key(
                accepted.key(),
                accepted.from_id(),
                accepted.chat_id(),
                now,
            )?
        };
        match outcome {
            FormCancelOutcome::Unavailable => {
                tracing::debug!(
                    chat_id = accepted.chat_id(),
                    "form cancel callback unavailable"
                );
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            FormCancelOutcome::Expired => {
                tracing::info!(chat_id = accepted.chat_id(), "form cancel callback expired");
                self.expire_form_action_best_effort(accepted.key()).await;
                self.answer_callback_best_effort(
                    accepted.callback_query_id(),
                    CALLBACK_UNAVAILABLE_REPLY,
                )
                .await;
                Ok(())
            }
            FormCancelOutcome::Claimed(claimed) => {
                self.abort_expiry_tasks_for_actions(&claimed.actions);
                self.clear_keyboards_for_forms(
                    std::slice::from_ref(&claimed.form),
                    &claimed.actions,
                )
                .await;
                self.clear_callback_keyboard_if_needed(accepted, &claimed.actions)
                    .await;
                let api = self
                    .cancel_form_api(
                        &claimed.form.session_id,
                        &claimed.form.form_id,
                        FORM_CANCEL_MESSAGE,
                        "form cancel callback",
                    )
                    .await;
                let (reply, notice) = match api {
                    FormCancelApiOutcome::Cancelled => {
                        (CALLBACK_FORM_CANCELLED_REPLY, FORM_CANCELLED_NOTICE)
                    }
                    FormCancelApiOutcome::AlreadySettled => (
                        CALLBACK_FORM_ALREADY_SETTLED_REPLY,
                        FORM_ALREADY_SETTLED_NOTICE,
                    ),
                    FormCancelApiOutcome::Failed => {
                        (CALLBACK_FORM_CANCEL_FAILED_REPLY, FORM_CANCEL_FAILED_NOTICE)
                    }
                };
                tracing::info!(
                    chat_id = claimed.form.chat_id,
                    session_id = %claimed.form.session_id,
                    form_id = %claimed.form.form_id,
                    api = api.as_str(),
                    actions_cleared = claimed.actions.len(),
                    "form cancelled from callback"
                );
                self.answer_callback_best_effort(accepted.callback_query_id(), reply)
                    .await;
                self.send_notice_best_effort(claimed.form.chat_id, notice)
                    .await;
                Ok(())
            }
        }
    }

    async fn clear_callback_keyboard_if_needed(
        &self,
        accepted: &AcceptedCallback,
        consumed_actions: &[PendingAction],
    ) {
        if let Some(message_id) = accepted.message_id()
            && !consumed_actions
                .iter()
                .any(|action| action.message_id.is_some())
        {
            self.clear_keyboard_best_effort(accepted.chat_id(), Some(message_id))
                .await;
        }
    }

    async fn handle_form_advanced(
        self: &Arc<Self>,
        form: PendingForm,
        consumed_actions: Vec<PendingAction>,
        next_action_key: String,
        _now: i64,
    ) -> Result<bool, RuntimeError> {
        self.abort_expiry_tasks_for_actions(&consumed_actions);
        self.clear_keyboards_for_actions(&consumed_actions).await;
        self.schedule_form_expiry(&next_action_key, form.expires_at);
        let buttons = match build_form_keyboard(&form, &next_action_key) {
            Ok(buttons) => buttons,
            Err(error) => {
                tracing::warn!(
                    chat_id = form.chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    error = %error,
                    "failed to build next form keyboard; cancelling form"
                );
                self.abort_expiry_task(&next_action_key);
                self.fail_safe_cancel_form(
                    form.chat_id,
                    &form.form_id,
                    FORM_NEXT_FIELD_FAILED_CANCEL_MESSAGE,
                    FORM_NEXT_FIELD_FAILED_CANCELLED_NOTICE,
                )
                .await;
                return Ok(false);
            }
        };
        let prompt = render_form_field_prompt(&form);
        let html = if form_message_too_long(&prompt) {
            form_document_controls_prompt(&form)
        } else {
            prompt.html
        };
        match self
            .send_form_controls(
                form.chat_id,
                &form.form_id,
                &html,
                &buttons,
                &next_action_key,
            )
            .await
        {
            Ok(_) => {
                tracing::info!(
                    chat_id = form.chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    field_index = form.current_field,
                    "form field answered; next prompt sent"
                );
                Ok(true)
            }
            Err(error) => {
                tracing::warn!(
                    chat_id = form.chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    error = %error,
                    "failed to send next form prompt; cancelling form"
                );
                self.abort_expiry_task(&next_action_key);
                self.fail_safe_cancel_form(
                    form.chat_id,
                    &form.form_id,
                    FORM_NEXT_FIELD_FAILED_CANCEL_MESSAGE,
                    FORM_NEXT_FIELD_FAILED_CANCELLED_NOTICE,
                )
                .await;
                Ok(false)
            }
        }
    }

    async fn handle_form_submit(
        &self,
        form: PendingForm,
        consumed_actions: Vec<PendingAction>,
        now: i64,
    ) -> Result<bool, RuntimeError> {
        self.abort_expiry_tasks_for_actions(&consumed_actions);
        self.clear_keyboards_for_actions(&consumed_actions).await;
        self.submit_form_answer(&form, now).await
    }

    async fn submit_form_answer(&self, form: &PendingForm, now: i64) -> Result<bool, RuntimeError> {
        let answer_map: serde_json::Map<String, Value> = form
            .answers
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        let answer = Value::Object(answer_map);
        let delivered = match self
            .opencode
            .reply_form(&form.session_id, &form.form_id, &answer)
            .await
        {
            Ok(()) => {
                tracing::info!(
                    chat_id = form.chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    fields = form.fields.len(),
                    "form answer delivered to OpenCode"
                );
                true
            }
            Err(error) => {
                tracing::warn!(
                    chat_id = form.chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    error = %error,
                    "form answer delivery failed; not retrying"
                );
                false
            }
        };
        let invalidation = {
            let store = lock_store(&self.store);
            store.finalize_pending_form(&form.form_id, delivered, now)?
        };
        if let Some(invalidation) = invalidation {
            self.finish_form_invalidation(invalidation).await;
        }
        let notice = if delivered {
            FORM_ANSWER_SUBMITTED_NOTICE
        } else {
            FORM_SUBMIT_FAILED_NOTICE
        };
        self.send_notice_best_effort(form.chat_id, notice).await;
        Ok(delivered)
    }

    async fn finish_form_invalidation(&self, invalidation: FormInvalidation) -> Vec<PendingAction> {
        self.abort_expiry_tasks_for_actions(&invalidation.actions);
        self.clear_keyboards_for_forms(&invalidation.forms, &invalidation.actions)
            .await;
        invalidation.actions
    }

    async fn clear_keyboards_for_forms(&self, forms: &[PendingForm], actions: &[PendingAction]) {
        let mut cleared = HashSet::new();
        for action in actions {
            if let Some(message_id) = action.message_id
                && cleared.insert((action.chat_id, message_id))
            {
                self.clear_keyboard_best_effort(action.chat_id, Some(message_id))
                    .await;
            }
        }
        for form in forms {
            if let Some(message_id) = form.message_id
                && cleared.insert((form.chat_id, message_id))
            {
                self.clear_keyboard_best_effort(form.chat_id, Some(message_id))
                    .await;
            }
        }
    }

    async fn send_form_controls(
        &self,
        chat_id: i64,
        form_id: &str,
        html: &str,
        buttons: &[Vec<InlineButton>],
        action_key: &str,
    ) -> Result<i64, TelegramError> {
        let message_id = self
            .telegram
            .send_formatted_message_with_keyboard(chat_id, html, FORMATTED_PARSE_MODE, buttons)
            .await?;
        {
            let store = lock_store(&self.store);
            if let Err(error) = store.set_pending_action_message_id(action_key, message_id) {
                tracing::warn!(
                    chat_id,
                    error = %error,
                    "failed to persist form message id"
                );
            }
            if let Err(error) = store.set_pending_form_message_id(form_id, message_id) {
                tracing::warn!(
                    chat_id,
                    error = %error,
                    "failed to persist form prompt message id"
                );
            }
        }
        Ok(message_id)
    }

    async fn fail_safe_cancel_form(
        &self,
        chat_id: i64,
        form_id: &str,
        cancel_message: &str,
        notice: &str,
    ) {
        let now = self.now();
        let claimed = { lock_store(&self.store).claim_pending_form_for_cancel(form_id, now) };
        match claimed {
            Ok(Some(claimed)) => {
                self.abort_expiry_tasks_for_actions(&claimed.actions);
                self.clear_keyboards_for_forms(
                    std::slice::from_ref(&claimed.form),
                    &claimed.actions,
                )
                .await;
                let api = self
                    .cancel_form_api(
                        &claimed.form.session_id,
                        &claimed.form.form_id,
                        cancel_message,
                        "form fail-safe cancel",
                    )
                    .await;
                tracing::info!(
                    chat_id = claimed.form.chat_id,
                    session_id = %claimed.form.session_id,
                    form_id = %claimed.form.form_id,
                    api = api.as_str(),
                    "form cancelled fail-safe"
                );
                self.send_notice_best_effort(claimed.form.chat_id, notice)
                    .await;
            }
            Ok(None) => {
                tracing::debug!(
                    chat_id,
                    form_id,
                    "fail-safe form cancel found no active form"
                );
                self.send_notice_best_effort(chat_id, notice).await;
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    form_id,
                    error = %error,
                    "failed to claim form for fail-safe cancellation"
                );
                self.send_notice_best_effort(chat_id, notice).await;
            }
        }
    }

    async fn cancel_form_api(
        &self,
        session_id: &str,
        form_id: &str,
        message: &str,
        context: &'static str,
    ) -> FormCancelApiOutcome {
        match self
            .opencode
            .cancel_form(session_id, form_id, Some(message))
            .await
        {
            Ok(()) => {
                tracing::info!(
                    session_id,
                    form_id,
                    context,
                    "OpenCode form cancellation delivered"
                );
                FormCancelApiOutcome::Cancelled
            }
            Err(OpencodeError::Api {
                status: 409,
                tag: Some(tag),
                ..
            }) if tag == "FormAlreadySettledError" => {
                tracing::info!(
                    session_id,
                    form_id,
                    context,
                    "OpenCode form was already settled"
                );
                FormCancelApiOutcome::AlreadySettled
            }
            Err(error) => {
                tracing::warn!(
                    session_id,
                    form_id,
                    context,
                    error = %error,
                    "OpenCode form cancellation failed; not retrying"
                );
                FormCancelApiOutcome::Failed
            }
        }
    }

    async fn expire_form_action_best_effort(&self, key: &str) {
        let now = self.now();
        let claimed = { lock_store(&self.store).claim_expired_form_action(key, now) };
        match claimed {
            Ok(Some(claimed)) => self.handle_claimed_expired_form(claimed, None).await,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(error = %error, "failed to claim expired form action");
            }
        }
    }

    async fn expire_form_by_id_best_effort(&self, form_id: &str) {
        let now = self.now();
        let claimed = { lock_store(&self.store).claim_expired_form(form_id, now) };
        match claimed {
            Ok(Some(claimed)) => self.handle_claimed_expired_form(claimed, None).await,
            Ok(None) => {}
            Err(error) => {
                tracing::warn!(error = %error, "failed to claim expired form");
            }
        }
    }

    async fn handle_claimed_expired_form(
        &self,
        claimed: ClaimedForm,
        current_task_key: Option<&str>,
    ) {
        for action in &claimed.actions {
            if current_task_key != Some(action.key.as_str()) {
                self.abort_expiry_task(&action.key);
            }
        }
        self.clear_keyboards_for_forms(std::slice::from_ref(&claimed.form), &claimed.actions)
            .await;
        let api = self
            .cancel_form_api(
                &claimed.form.session_id,
                &claimed.form.form_id,
                FORM_EXPIRED_CANCEL_MESSAGE,
                "form expiry",
            )
            .await;
        let notice = match api {
            FormCancelApiOutcome::Cancelled | FormCancelApiOutcome::AlreadySettled => {
                FORM_EXPIRED_NOTICE
            }
            FormCancelApiOutcome::Failed => FORM_EXPIRED_CANCEL_FAILED_NOTICE,
        };
        self.send_notice_best_effort(claimed.form.chat_id, notice)
            .await;
        tracing::info!(
            chat_id = claimed.form.chat_id,
            session_id = %claimed.form.session_id,
            form_id = %claimed.form.form_id,
            api = api.as_str(),
            siblings_cleared = claimed.actions.len(),
            "form expired and was cancelled"
        );
    }

    fn schedule_form_expiry(self: &Arc<Self>, key: &str, expires_at: i64) {
        let mut tasks = lock_expiry_tasks(&self.expiry_tasks);
        if tasks.contains_key(key) {
            return;
        }
        let dialogue = Arc::clone(self);
        let key_owned = key.to_owned();
        let handle = tokio::spawn(async move {
            dialogue.run_form_expiry_task(&key_owned, expires_at).await;
        });
        tasks.insert(key.to_owned(), handle.abort_handle());
    }

    async fn run_form_expiry_task(self: &Arc<Self>, key: &str, expires_at: i64) {
        loop {
            let now = self.now();
            if now >= expires_at {
                let claimed = { lock_store(&self.store).claim_expired_form_action(key, now) };
                match claimed {
                    Ok(Some(claimed)) => {
                        tracing::debug!(
                            chat_id = claimed.form.chat_id,
                            form_id = %claimed.form.form_id,
                            "claimed expired form action"
                        );
                        self.handle_claimed_expired_form(claimed, Some(key)).await;
                        break;
                    }
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(error = %error, "failed to claim expired form action");
                        break;
                    }
                }
            }
            let remaining = u64::try_from(expires_at.saturating_sub(now))
                .unwrap_or(0)
                .max(1);
            tokio::time::sleep(Duration::from_secs(remaining)).await;
        }
        lock_expiry_tasks(&self.expiry_tasks).remove(key);
    }

    async fn reconcile_form_actions(self: &Arc<Self>) -> Result<(), RuntimeError> {
        let now = self.now();
        let forms = lock_store(&self.store).list_active_forms()?;
        for form in forms {
            if form.expires_at <= now {
                let claimed = { lock_store(&self.store).claim_expired_form(&form.form_id, now)? };
                if let Some(claimed) = claimed {
                    self.handle_claimed_expired_form(claimed, None).await;
                }
                continue;
            }
            let action = { lock_store(&self.store).active_form_action(&form.form_id)? };
            match action {
                Some(action) => {
                    if action.expires_at <= now {
                        let claimed = {
                            lock_store(&self.store).claim_expired_form_action(&action.key, now)?
                        };
                        if let Some(claimed) = claimed {
                            self.handle_claimed_expired_form(claimed, None).await;
                        }
                        continue;
                    }
                    self.schedule_form_expiry(&action.key, action.expires_at);
                    if action.message_id.is_none() {
                        match self.send_form_field_prompt(&form, &action.key).await {
                            Ok(_) => tracing::info!(
                                chat_id = form.chat_id,
                                session_id = %form.session_id,
                                form_id = %form.form_id,
                                "form field prompt resumed during reconciliation"
                            ),
                            Err(error) => {
                                tracing::warn!(
                                    chat_id = form.chat_id,
                                    session_id = %form.session_id,
                                    form_id = %form.form_id,
                                    error = %error,
                                    "failed to resume form prompt; cancelling form"
                                );
                                self.abort_expiry_task(&action.key);
                                self.fail_safe_cancel_form(
                                    form.chat_id,
                                    &form.form_id,
                                    FORM_NEXT_FIELD_FAILED_CANCEL_MESSAGE,
                                    FORM_NEXT_FIELD_FAILED_CANCELLED_NOTICE,
                                )
                                .await;
                            }
                        }
                    }
                }
                None => {
                    let key = Uuid::new_v4().simple().to_string();
                    let pending = NewPendingAction {
                        key: key.clone(),
                        kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
                        chat_id: form.chat_id,
                        from_id: form.from_id,
                        session_id: Some(form.session_id.clone()),
                        prompt_text: String::new(),
                        message_id: None,
                        permission: None,
                        form_id: Some(form.form_id.clone()),
                        attachments: Vec::new(),
                        created_at: now,
                        expires_at: form.expires_at,
                    };
                    let created = { lock_store(&self.store).create_pending_action(&pending) };
                    match created {
                        Ok(_) => {
                            self.schedule_form_expiry(&key, form.expires_at);
                            if let Err(error) = self.send_form_field_prompt(&form, &key).await {
                                tracing::warn!(
                                    chat_id = form.chat_id,
                                    session_id = %form.session_id,
                                    form_id = %form.form_id,
                                    error = %error,
                                    "failed to resume form prompt; cancelling form"
                                );
                                self.abort_expiry_task(&key);
                                self.fail_safe_cancel_form(
                                    form.chat_id,
                                    &form.form_id,
                                    FORM_NEXT_FIELD_FAILED_CANCEL_MESSAGE,
                                    FORM_NEXT_FIELD_FAILED_CANCELLED_NOTICE,
                                )
                                .await;
                            }
                        }
                        Err(StoreError::PendingActionExists) => {
                            tracing::debug!(
                                session_id = %form.session_id,
                                form_id = %form.form_id,
                                "form action already exists; skipping resume"
                            );
                        }
                        Err(error) => return Err(error.into()),
                    }
                }
            }
        }

        let submitting = lock_store(&self.store).list_submitting_forms()?;
        for form in submitting {
            let invalidation = {
                let store = lock_store(&self.store);
                store.finalize_pending_form(&form.form_id, false, now)?
            };
            if let Some(invalidation) = invalidation {
                self.finish_form_invalidation(invalidation).await;
                self.send_notice_best_effort(form.chat_id, FORM_SUBMITTING_RECONCILE_NOTICE)
                    .await;
                tracing::info!(
                    chat_id = form.chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    "submitting form cleaned after restart without resubmission"
                );
            }
        }
        Ok(())
    }

    async fn send_form_field_prompt(
        &self,
        form: &PendingForm,
        action_key: &str,
    ) -> Result<i64, RuntimeError> {
        let buttons = build_form_keyboard(form, action_key)?;
        let prompt = render_form_field_prompt(form);
        let html = if form_message_too_long(&prompt) {
            form_document_controls_prompt(form)
        } else {
            prompt.html
        };
        Ok(self
            .send_form_controls(form.chat_id, &form.form_id, &html, &buttons, action_key)
            .await?)
    }

    async fn handle_form_created_event(
        self: &Arc<Self>,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        let info = match decode_form_created(event) {
            Ok(info) => info,
            Err(error) => {
                tracing::warn!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed form.created event"
                );
                return Ok(());
            }
        };
        self.handle_form_info(info).await
    }

    async fn handle_form_info(self: &Arc<Self>, info: FormInfo) -> Result<(), RuntimeError> {
        if info.id.trim().is_empty() || info.session_id.trim().is_empty() {
            tracing::warn!("ignored form request with empty identifiers");
            return Ok(());
        }
        let active_run = { lock_store(&self.store).active_run(&info.session_id)? };
        let Some(run) = active_run else {
            tracing::info!(
                session_id = %info.session_id,
                "form request for session without an active run ignored"
            );
            return Ok(());
        };
        let chat_id = run.chat_id;
        let Ok(from_id) = u64::try_from(chat_id) else {
            tracing::warn!(
                chat_id,
                session_id = %info.session_id,
                "form request chat is not a positive private user id; ignoring"
            );
            return Ok(());
        };
        if from_id == 0 {
            tracing::warn!(
                chat_id,
                session_id = %info.session_id,
                "form request chat is not a positive private user id; ignoring"
            );
            return Ok(());
        }
        let now = self.now();
        let expires_at = now.saturating_add(self.confirmation_ttl_secs);
        let fields = pending_form_fields(&info);
        let new_form = NewPendingForm {
            form_id: info.id.clone(),
            session_id: info.session_id.clone(),
            chat_id,
            from_id,
            title: info.title.clone(),
            fields,
            created_at: now,
            expires_at,
        };
        let created_form = { lock_store(&self.store).create_pending_form(&new_form) };
        let form = match created_form {
            Ok(form) => form,
            Err(StoreError::PendingFormExists) => {
                tracing::debug!(
                    session_id = %info.session_id,
                    form_id = %info.id,
                    "duplicate form request ignored"
                );
                return Ok(());
            }
            Err(StoreError::InvalidInput(reason)) => {
                tracing::warn!(
                    session_id = %info.session_id,
                    form_id = %info.id,
                    reason,
                    "ignored invalid form request"
                );
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        let overview = render_form_overview(&form);
        let field_prompt = render_form_field_prompt(&form);
        let initial_html = format!("{}\n\n{}", overview.html, field_prompt.html);
        let long = utf16_len(&initial_html) > FORM_SAFE_MESSAGE_UTF16_UNITS
            || utf16_len(&overview.plain) > FORM_SAFE_MESSAGE_UTF16_UNITS;
        let key = Uuid::new_v4().simple().to_string();
        let pending = NewPendingAction {
            key: key.clone(),
            kind: PENDING_ACTION_KIND_FORM_CHOICE.to_owned(),
            chat_id,
            from_id,
            session_id: Some(form.session_id.clone()),
            prompt_text: String::new(),
            message_id: None,
            permission: None,
            form_id: Some(form.form_id.clone()),
            attachments: Vec::new(),
            created_at: now,
            expires_at,
        };
        let action_created = { lock_store(&self.store).create_pending_action(&pending) };
        if let Err(error) = action_created {
            match error {
                StoreError::PendingActionExists => tracing::warn!(
                    chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    "form action already exists; cancelling form fail-safe"
                ),
                other => tracing::error!(
                    chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    error = %other,
                    "failed to persist form action; cancelling form fail-safe"
                ),
            }
            self.fail_safe_cancel_form(
                chat_id,
                &form.form_id,
                FORM_DELIVERY_FAILED_CANCEL_MESSAGE,
                FORM_REQUEST_CONTROLS_FAILED_CANCELLED_NOTICE,
            )
            .await;
            return Ok(());
        }
        if long {
            let filename = format!("{FORM_REQUEST_DOCUMENT_PREFIX}{}.txt", &key[..12]);
            if let Err(error) = self
                .telegram
                .send_document(
                    chat_id,
                    &filename,
                    overview.plain.as_bytes(),
                    Some(FORM_REQUEST_DOCUMENT_CAPTION),
                    None,
                )
                .await
            {
                tracing::warn!(
                    chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    error = %error,
                    "failed to deliver full form document; cancelling form"
                );
                self.fail_safe_cancel_form(
                    chat_id,
                    &form.form_id,
                    FORM_DELIVERY_FAILED_CANCEL_MESSAGE,
                    FORM_REQUEST_DOCUMENT_FAILED_CANCELLED_NOTICE,
                )
                .await;
                return Ok(());
            }
        }
        let buttons = match build_form_keyboard(&form, &key) {
            Ok(buttons) => buttons,
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id = %form.session_id,
                    form_id = %form.form_id,
                    error = %error,
                    "failed to build form keyboard; cancelling form"
                );
                self.fail_safe_cancel_form(
                    chat_id,
                    &form.form_id,
                    FORM_DELIVERY_FAILED_CANCEL_MESSAGE,
                    FORM_REQUEST_CONTROLS_FAILED_CANCELLED_NOTICE,
                )
                .await;
                return Ok(());
            }
        };
        let controls_html = if long {
            form_document_controls_prompt(&form)
        } else {
            initial_html
        };
        if let Err(error) = self
            .send_form_controls(chat_id, &form.form_id, &controls_html, &buttons, &key)
            .await
        {
            tracing::warn!(
                chat_id,
                session_id = %form.session_id,
                form_id = %form.form_id,
                error = %error,
                "failed to send form controls; cancelling form"
            );
            self.fail_safe_cancel_form(
                chat_id,
                &form.form_id,
                FORM_DELIVERY_FAILED_CANCEL_MESSAGE,
                FORM_REQUEST_CONTROLS_FAILED_CANCELLED_NOTICE,
            )
            .await;
            return Ok(());
        }
        self.schedule_form_expiry(&key, expires_at);
        tracing::info!(
            chat_id,
            session_id = %form.session_id,
            form_id = %form.form_id,
            fields = form.fields.len(),
            document = long,
            "form request controls sent"
        );
        Ok(())
    }

    async fn handle_form_replied_event(&self, event: &ServerEvent) -> Result<(), RuntimeError> {
        let replied = match decode_form_replied(event) {
            Ok(replied) => replied,
            Err(error) => {
                tracing::warn!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed form.replied event"
                );
                return Ok(());
            }
        };
        if replied.id.trim().is_empty() || replied.session_id.trim().is_empty() {
            tracing::warn!(
                kind = %event.kind,
                "ignored form.replied event with empty identifiers"
            );
            return Ok(());
        }
        self.invalidate_form_from_event(&replied.id, &replied.session_id, true)
            .await
    }

    async fn handle_form_cancelled_event(&self, event: &ServerEvent) -> Result<(), RuntimeError> {
        let cancelled = match decode_form_cancelled(event) {
            Ok(cancelled) => cancelled,
            Err(error) => {
                tracing::warn!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed form.cancelled event"
                );
                return Ok(());
            }
        };
        if cancelled.id.trim().is_empty() || cancelled.session_id.trim().is_empty() {
            tracing::warn!(
                kind = %event.kind,
                "ignored form.cancelled event with empty identifiers"
            );
            return Ok(());
        }
        self.invalidate_form_from_event(&cancelled.id, &cancelled.session_id, false)
            .await
    }

    async fn invalidate_form_from_event(
        &self,
        form_id: &str,
        session_id: &str,
        settled: bool,
    ) -> Result<(), RuntimeError> {
        let now = self.now();
        let invalidation = {
            let store = lock_store(&self.store);
            store.invalidate_pending_form_for_event(form_id, session_id, settled, now)?
        };
        if let Some(invalidation) = invalidation {
            let forms = invalidation.forms.len();
            let actions = self.finish_form_invalidation(invalidation).await.len();
            tracing::debug!(
                session_id,
                form_id,
                settled,
                forms,
                actions,
                "form event cleaned local form state"
            );
        }
        Ok(())
    }

    async fn clear_session_ui_actions(&self, session_id: &str) {
        self.clear_session_permission_actions(session_id).await;
        self.clear_session_form_actions(session_id).await;
    }

    async fn clear_session_form_actions(&self, session_id: &str) {
        let result = {
            lock_store(&self.store).invalidate_pending_forms_for_session(session_id, self.now())
        };
        match result {
            Ok(invalidation) => {
                let forms = invalidation.forms.len();
                let actions = self.finish_form_invalidation(invalidation).await.len();
                if forms > 0 || actions > 0 {
                    tracing::debug!(session_id, forms, actions, "cleared session form UI");
                }
            }
            Err(error) => {
                tracing::warn!(
                    session_id,
                    error = %error,
                    "failed to invalidate pending form actions for session"
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn enqueue_queued_prompt(
        &self,
        chat_id: i64,
        session_id: &str,
        prompt_text: String,
        prompt_message_id: String,
        priority: i64,
        created_at: i64,
        attachments: Vec<MediaAttachment>,
    ) -> Result<(), StoreError> {
        lock_store(&self.store).enqueue_prompt(&NewQueuedPrompt {
            chat_id,
            session_id: session_id.to_owned(),
            prompt_text,
            prompt_message_id,
            priority,
            created_at,
            attachments,
        })?;
        Ok(())
    }

    async fn answer_callback_best_effort(&self, callback_query_id: &str, text: &str) {
        if let Err(error) = self
            .telegram
            .answer_callback_query(callback_query_id, Some(text))
            .await
        {
            tracing::warn!(
                error = %error,
                "failed to answer Telegram callback query; continuing"
            );
        }
    }

    async fn start_next_queued_if_idle(&self, session_id: &str) -> Result<(), RuntimeError> {
        if self.is_canceling(session_id) || self.is_in_flight(session_id) {
            return Ok(());
        }

        let started = {
            let _start_guard = lock_queue_start(&self.queue_start_lock);
            if self.is_canceling(session_id) || self.is_in_flight(session_id) {
                return Ok(());
            }
            let store = lock_store(&self.store);
            if store.active_run(session_id)?.is_some() {
                return Ok(());
            }
            let Some(queued) = store.dequeue_next_prompt(session_id)? else {
                return Ok(());
            };
            self.mark_in_flight(session_id);
            let created = store.create_run(
                queued.chat_id,
                session_id,
                Some(&queued.prompt_message_id),
                self.now(),
            );
            match created {
                Ok(run) => QueuedStart::Started(run, Box::new(queued)),
                Err(StoreError::ActiveRunExists { .. }) => {
                    let requeued = store.enqueue_prompt(&new_queued_prompt_from_record(&queued));
                    drop(store);
                    self.clear_in_flight(session_id);
                    if let Err(error) = requeued {
                        tracing::error!(
                            session_id,
                            error = %error,
                            "failed to requeue prompt after active-run race"
                        );
                        return Err(error.into());
                    }
                    QueuedStart::Skipped
                }
                Err(error) => {
                    let requeued = store.enqueue_prompt(&new_queued_prompt_from_record(&queued));
                    drop(store);
                    self.clear_in_flight(session_id);
                    if let Err(requeue_error) = requeued {
                        tracing::error!(
                            session_id,
                            error = %requeue_error,
                            "failed to restore queued prompt after store error"
                        );
                    }
                    return Err(error.into());
                }
            }
        };
        let QueuedStart::Started(run, queued) = started else {
            return Ok(());
        };
        let QueuedPrompt {
            chat_id,
            prompt_text,
            prompt_message_id,
            attachments,
            ..
        } = *queued;
        // The marker is transient and computed from the chat's current mode
        // when the queued prompt actually starts dispatch; stored rows keep
        // the original untagged caption/text.
        let mode = self.chat_mode(chat_id)?;
        let is_image = is_image_attachment_list(&attachments);
        let media = classify_queued_media(&attachments);
        let (request, pdf_info, voice_info) = match media {
            QueuedMedia::Plain => (
                PromptRequest {
                    id: Some(prompt_message_id),
                    text: append_telegram_marker(prompt_text, mode),
                    delivery: Delivery::Queue,
                    resume: Some(true),
                    files: Vec::new(),
                },
                None,
                None,
            ),
            QueuedMedia::Images(images) => {
                let is_album = images.len() > 1;
                let prepared = match self.prepare_media_prompt(chat_id, &images, is_album).await {
                    MediaPreparation::Ready(prepared) => prepared,
                    MediaPreparation::Refused(reply) => {
                        tracing::warn!(
                            chat_id,
                            run_id = run.id,
                            session_id,
                            error_kind = "image_refused",
                            album = is_album,
                            images = images.len(),
                            "queued media prompt could not be prepared; not retried automatically"
                        );
                        self.fail_queued_media_preparation(&run, session_id, chat_id, reply)
                            .await?;
                        return Ok(());
                    }
                };
                (
                    build_media_prompt_request(prompt_message_id, &prompt_text, &prepared, mode),
                    None,
                    None,
                )
            }
            QueuedMedia::Pdf(pdf) => {
                let prepared = match self.prepare_pdf_prompt(chat_id, &pdf).await {
                    PdfPreparation::Ready(prepared) => prepared,
                    PdfPreparation::Refused(reply) => {
                        tracing::warn!(
                            chat_id,
                            run_id = run.id,
                            session_id,
                            error_kind = "pdf_refused",
                            "queued pdf prompt could not be prepared; not retried automatically"
                        );
                        self.fail_queued_media_preparation(&run, session_id, chat_id, reply)
                            .await?;
                        return Ok(());
                    }
                };
                let info = PdfPromptLog {
                    bytes: prepared.bytes,
                    chars: prepared.chars,
                    truncated: prepared.truncated,
                };
                (
                    build_pdf_prompt_request(prompt_message_id, &prompt_text, &prepared, mode),
                    Some(info),
                    None,
                )
            }
            QueuedMedia::Voice(voice) => {
                let Some(model) = self.voice_transcription_model.clone() else {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error_kind = "voice_not_enabled",
                        "queued voice prompt refused: voice transcription is not enabled"
                    );
                    self.fail_queued_media_preparation(
                        &run,
                        session_id,
                        chat_id,
                        VOICE_NOT_ENABLED_REPLY,
                    )
                    .await?;
                    return Ok(());
                };
                if let Some(reply) = voice_metadata_refusal(&voice) {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error_kind = "voice_refused",
                        "queued voice metadata refused without download"
                    );
                    self.fail_queued_media_preparation(&run, session_id, chat_id, reply)
                        .await?;
                    return Ok(());
                }
                let Some((_project_name, project_path)) = self.current_project(chat_id)? else {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error_kind = "voice_model_unavailable",
                        "queued voice transcription refused: no trusted project"
                    );
                    self.fail_queued_media_preparation(
                        &run,
                        session_id,
                        chat_id,
                        VOICE_NOT_AVAILABLE_REPLY,
                    )
                    .await?;
                    return Ok(());
                };
                if !self
                    .opencode
                    .validate_transcription_model(&project_path, &model)
                    .await
                {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error_kind = "voice_model_unavailable",
                        "queued voice transcription refused: model unavailable or lacks audio capability"
                    );
                    self.fail_queued_media_preparation(
                        &run,
                        session_id,
                        chat_id,
                        VOICE_NOT_AVAILABLE_REPLY,
                    )
                    .await?;
                    return Ok(());
                }
                let audio = match self.prepare_voice_audio(chat_id, &voice).await {
                    VoiceAudioPreparation::Ready(audio) => audio,
                    VoiceAudioPreparation::Refused(reply) => {
                        tracing::warn!(
                            chat_id,
                            run_id = run.id,
                            session_id,
                            error_kind = "voice_refused",
                            "queued voice prompt could not be prepared; not retried automatically"
                        );
                        self.fail_queued_media_preparation(&run, session_id, chat_id, reply)
                            .await?;
                        return Ok(());
                    }
                };
                let prepared = match self
                    .transcribe_voice(chat_id, &model, voice.duration_secs, &audio.bytes)
                    .await
                {
                    Ok(prepared) => prepared,
                    Err(reply) => {
                        tracing::warn!(
                            chat_id,
                            run_id = run.id,
                            session_id,
                            error_kind = "voice_transcription_refused",
                            "queued voice transcription failed; not retried automatically"
                        );
                        self.fail_queued_media_preparation(&run, session_id, chat_id, reply)
                            .await?;
                        return Ok(());
                    }
                };
                let info = VoicePromptLog {
                    bytes: prepared.bytes,
                    duration_secs: prepared.duration_secs,
                    chars: prepared.chars,
                };
                (
                    build_voice_prompt_request(prompt_message_id, prepared.transcript, mode),
                    None,
                    Some(info),
                )
            }
            QueuedMedia::Unsupported => {
                tracing::warn!(
                    chat_id,
                    run_id = run.id,
                    session_id,
                    error_kind = "unsupported_attachment",
                    "queued prompt attachment metadata unsupported; not retried automatically"
                );
                self.fail_queued_media_preparation(
                    &run,
                    session_id,
                    chat_id,
                    ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY,
                )
                .await?;
                return Ok(());
            }
        };
        let result = self.opencode.prompt(session_id, &request).await;
        match result {
            Ok(_) => {
                self.clear_in_flight(session_id);
                if let Some(info) = voice_info {
                    tracing::info!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        mime = VOICE_MIME,
                        bytes = info.bytes,
                        duration_secs = info.duration_secs,
                        chars = info.chars,
                        "queued voice prompt accepted by OpenCode"
                    );
                } else if let Some(info) = pdf_info {
                    tracing::info!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        mime = PDF_MIME,
                        bytes = info.bytes,
                        chars = info.chars,
                        truncated = info.truncated,
                        "queued pdf prompt accepted by OpenCode"
                    );
                } else {
                    tracing::info!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        image = is_image,
                        "queued prompt accepted by OpenCode"
                    );
                }
                Ok(())
            }
            Err(error) => {
                if voice_info.is_some() {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error_kind = opencode_error_kind(&error),
                        status = opencode_error_http_status(&error),
                        "queued OpenCode voice prompt failed; run will not be retried automatically"
                    );
                } else if pdf_info.is_some() {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error_kind = opencode_error_kind(&error),
                        status = opencode_error_http_status(&error),
                        "queued OpenCode pdf prompt failed; run will not be retried automatically"
                    );
                } else if is_image {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error_kind = opencode_error_kind(&error),
                        status = opencode_error_http_status(&error),
                        "queued OpenCode image prompt failed; run will not be retried automatically"
                    );
                } else {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        session_id,
                        error = %error,
                        "queued OpenCode prompt failed; run will not be retried automatically"
                    );
                }
                self.stop_streaming(run.id).await;
                let transition = self.transition_run(run.id, RunStatus::Failed);
                self.clear_in_flight(session_id);
                transition?;
                if let Err(notice_error) = self.send_text(chat_id, PROMPT_FAILED_REPLY).await {
                    tracing::warn!(
                        chat_id,
                        run_id = run.id,
                        error = %notice_error,
                        "failed to send queued prompt failure notice"
                    );
                }
                Ok(())
            }
        }
    }

    async fn fail_queued_media_preparation(
        &self,
        run: &RunRecord,
        session_id: &str,
        chat_id: i64,
        reply: &str,
    ) -> Result<(), RuntimeError> {
        self.stop_streaming(run.id).await;
        let transition = self.transition_run(run.id, RunStatus::Failed);
        self.clear_in_flight(session_id);
        transition?;
        if let Err(notice_error) = self.send_text(chat_id, reply).await {
            tracing::warn!(
                chat_id,
                run_id = run.id,
                error = %notice_error,
                "failed to send queued media refusal notice"
            );
        }
        Ok(())
    }

    /// Handles an admitted native Telegram draft Stop update.
    ///
    /// `draft_id` is the positive GhostLink run ID used when the draft was
    /// created; `chat_id` is the allowlisted private chat confirmed by ingress
    /// admission. Only an active run with `id == draft_id` and
    /// `run.chat_id == chat_id` can be affected. A successful interrupt request
    /// stops and suppresses further drafts for that run, clears queued prompts
    /// for its session (aligned with `/cancel`), and leaves terminal cleanup and
    /// the aborted notice to the interrupted event or reconciliation. A failed
    /// interrupt leaves the run and queue unchanged, never retries
    /// automatically, and enqueues one static informational notice through the
    /// outbox. Double, replayed, unknown, mismatched-chat, and inactive stops
    /// are ignored without another interrupt.
    pub async fn handle_stopped_generation(
        self: &Arc<Self>,
        chat_id: i64,
        draft_id: i64,
    ) -> Result<(), RuntimeError> {
        let result = self
            .handle_stopped_generation_inner(chat_id, draft_id)
            .await;
        #[cfg(test)]
        self.auto_drain_outbox().await;
        result
    }

    async fn handle_stopped_generation_inner(
        &self,
        chat_id: i64,
        draft_id: i64,
    ) -> Result<(), RuntimeError> {
        if chat_id <= 0 || draft_id <= 0 {
            tracing::debug!(
                chat_id,
                draft_id,
                "native draft stop ignored for non-positive identifiers"
            );
            return Ok(());
        }
        let run = { lock_store(&self.store).get_run(draft_id)? };
        let Some(run) = run else {
            tracing::debug!(
                chat_id,
                draft_id,
                "native draft stop ignored; no matching run"
            );
            return Ok(());
        };
        if !run.status.is_active() {
            tracing::debug!(
                chat_id,
                draft_id,
                status = run.status.as_str(),
                "native draft stop ignored; run is not active"
            );
            return Ok(());
        }
        if run.chat_id != chat_id {
            tracing::debug!(
                chat_id,
                run_id = run.id,
                run_chat_id = run.chat_id,
                "native draft stop ignored; owner chat mismatch"
            );
            return Ok(());
        }
        if !self.claim_native_stop(run.id) {
            tracing::debug!(
                chat_id,
                run_id = run.id,
                session_id = %run.session_id,
                "native draft stop already requested for run"
            );
            return Ok(());
        }
        self.mark_canceling(&run.session_id);
        self.stop_streaming(run.id).await;
        let interrupt_result = self.opencode.interrupt(&run.session_id, false).await;
        match interrupt_result {
            Ok(_) => {
                let cleared_result = {
                    let store = lock_store(&self.store);
                    store.clear_queued_prompts(&run.session_id)
                };
                self.clear_canceling(&run.session_id);
                let cleared = match cleared_result {
                    Ok(cleared) => cleared,
                    Err(error) => {
                        tracing::warn!(
                            chat_id,
                            run_id = run.id,
                            session_id = %run.session_id,
                            error = %error,
                            "failed to clear queued prompts after native draft stop"
                        );
                        return Err(error.into());
                    }
                };
                tracing::info!(
                    chat_id,
                    run_id = run.id,
                    session_id = %run.session_id,
                    cleared_queued = cleared,
                    "OpenCode interrupt requested by native draft stop"
                );
                Ok(())
            }
            Err(error) => {
                self.clear_canceling(&run.session_id);
                let (error_kind, status) = opencode_error_fields(&error);
                tracing::warn!(
                    chat_id,
                    run_id = run.id,
                    session_id = %run.session_id,
                    error_kind,
                    status,
                    "OpenCode interrupt request failed for native draft stop; leaving run and queue unchanged"
                );
                self.send_notice_best_effort(run.chat_id, STOP_FAILED_NOTICE)
                    .await;
                Ok(())
            }
        }
    }

    async fn handle_cancel(&self, chat_id: i64) -> Result<(), RuntimeError> {
        let session_id = { lock_store(&self.store).get_session(chat_id)? };
        let Some(session_id) = session_id else {
            return self.reply(chat_id, CANCEL_NO_ACTIVE_REPLY).await;
        };
        let active_run_id = {
            lock_store(&self.store)
                .active_run(&session_id)?
                .map(|run| run.id)
        };
        let Some(active_run_id) = active_run_id else {
            return self.reply(chat_id, CANCEL_NO_ACTIVE_REPLY).await;
        };

        self.mark_canceling(&session_id);
        let interrupt_result = self.opencode.interrupt(&session_id, false).await;
        match interrupt_result {
            Ok(_) => {
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    "OpenCode interrupt requested by /cancel"
                );
                self.stop_streaming(active_run_id).await;
                let cleared = {
                    let store = lock_store(&self.store);
                    store.clear_queued_prompts(&session_id)
                };
                self.clear_canceling(&session_id);
                let cleared = match cleared {
                    Ok(cleared) => cleared,
                    Err(error) => return Err(error.into()),
                };
                tracing::info!(
                    chat_id,
                    session_id = %session_id,
                    cleared_queued = cleared,
                    "cancellation requested; queued prompts cleared"
                );
                if let Err(error) = self.start_next_queued_if_idle(&session_id).await {
                    tracing::warn!(
                        chat_id,
                        session_id = %session_id,
                        error = %error,
                        "failed to start queued prompt after cancellation cleanup"
                    );
                }
                self.reply(chat_id, CANCEL_REQUESTED_REPLY).await
            }
            Err(error) => {
                tracing::warn!(
                    chat_id,
                    session_id = %session_id,
                    error = %error,
                    "OpenCode interrupt failed for /cancel; leaving run and queue unchanged"
                );
                self.clear_canceling(&session_id);
                if let Err(start_error) = self.start_next_queued_if_idle(&session_id).await {
                    tracing::warn!(
                        chat_id,
                        session_id = %session_id,
                        error = %start_error,
                        "failed to drain queue after interrupt error"
                    );
                }
                self.reply(chat_id, CANCEL_FAILED_REPLY).await
            }
        }
    }

    /// Handles one streaming text/tool event for an active run.
    ///
    /// Events for unknown or inactive sessions, malformed payloads, duplicates,
    /// and stale events are ignored at debug level without logging content.
    async fn handle_streaming_event(&self, event: &ServerEvent) -> Result<(), RuntimeError> {
        enum Decoded {
            Started(SessionTextStarted),
            Delta(SessionTextDelta),
            Ended(SessionTextEnded),
            Tool(SessionToolEvent),
        }

        impl Decoded {
            fn session_id(&self) -> &str {
                match self {
                    Self::Started(event) => &event.session_id,
                    Self::Delta(event) => &event.session_id,
                    Self::Ended(event) => &event.session_id,
                    Self::Tool(event) => &event.session_id,
                }
            }
        }

        let decoded = match event.kind.as_str() {
            "session.text.started" => decode_session_text_started(event).map(Decoded::Started),
            "session.text.delta" => decode_session_text_delta(event).map(Decoded::Delta),
            "session.text.ended" => decode_session_text_ended(event).map(Decoded::Ended),
            _ => decode_session_tool_event(event).map(Decoded::Tool),
        };
        let decoded = match decoded {
            Ok(decoded) => decoded,
            Err(error) => {
                tracing::debug!(
                    kind = %event.kind,
                    error = %error,
                    "ignored malformed OpenCode streaming event"
                );
                return Ok(());
            }
        };
        let session_id = decoded.session_id().to_owned();
        let active_run = { lock_store(&self.store).active_run(&session_id)? };
        let Some(run) = active_run else {
            tracing::debug!(
                kind = %event.kind,
                session_id,
                "streaming event for session without an active run ignored"
            );
            return Ok(());
        };
        if run.chat_id <= 0 || run.id <= 0 {
            tracing::debug!(
                kind = %event.kind,
                run_id = run.id,
                chat_id = run.chat_id,
                "streaming event for non-private chat or invalid run id ignored"
            );
            return Ok(());
        }
        if lock_run_set(&self.suppressed_draft_runs).contains(&run.id) {
            tracing::debug!(
                kind = %event.kind,
                run_id = run.id,
                "streaming event ignored after draft stop was requested"
            );
            return Ok(());
        }

        let stale_handle = {
            let mut streams = lock_draft_streams(&self.draft_streams);
            if streams
                .get(&run.id)
                .is_some_and(|handle| handle.session_id() != run.session_id)
            {
                streams.remove(&run.id)
            } else {
                None
            }
        };
        if let Some(handle) = stale_handle {
            handle.stop().await;
        }

        // Re-check after any await so a run finalized in between cannot receive
        // a freshly spawned draft worker.
        let still_active = { lock_store(&self.store).active_run(&session_id)? };
        if !still_active.is_some_and(|current| current.id == run.id) {
            tracing::debug!(
                kind = %event.kind,
                run_id = run.id,
                "streaming event arrived after run finalization; ignored"
            );
            return Ok(());
        }

        let event_id = event.id.as_deref();
        let changed = {
            let mut streams = lock_draft_streams(&self.draft_streams);
            if lock_run_set(&self.suppressed_draft_runs).contains(&run.id) {
                tracing::debug!(
                    kind = %event.kind,
                    run_id = run.id,
                    "streaming event ignored after draft stop was requested"
                );
                return Ok(());
            }
            let handle = streams.entry(run.id).or_insert_with(|| {
                DraftHandle::spawn(
                    Arc::clone(&self.telegram),
                    run.session_id.clone(),
                    run.chat_id,
                    run.id,
                    self.draft_throttle,
                )
            });
            match &decoded {
                Decoded::Started(event) => handle.apply_text_started(event_id, event),
                Decoded::Delta(event) => handle.apply_text_delta(event_id, event),
                Decoded::Ended(event) => handle.apply_text_ended(event_id, event),
                Decoded::Tool(event) => handle.apply_tool_event(event_id, event),
            }
        };
        if !changed {
            tracing::debug!(
                kind = %event.kind,
                run_id = run.id,
                "streaming event produced no preview change"
            );
        }
        Ok(())
    }

    /// Aborts streaming draft workers and pending expiry tasks during daemon
    /// shutdown. Persisted runs/actions/forms remain for startup recovery.
    pub(crate) async fn shutdown_background_tasks(&self) {
        let streams: Vec<DraftHandle> = {
            let mut streams = lock_draft_streams(&self.draft_streams);
            streams.drain().map(|(_, handle)| handle).collect()
        };
        for handle in streams {
            handle.stop().await;
        }
        let expiry: Vec<AbortHandle> = {
            let mut tasks = lock_expiry_tasks(&self.expiry_tasks);
            tasks.drain().map(|(_, handle)| handle).collect()
        };
        for handle in expiry {
            handle.abort();
        }
    }

    async fn stop_streaming(&self, run_id: i64) {
        lock_run_set(&self.suppressed_draft_runs).insert(run_id);
        let handle = { lock_draft_streams(&self.draft_streams).remove(&run_id) };
        if let Some(handle) = handle {
            handle.stop().await;
            tracing::debug!(run_id, "streaming draft stopped for run");
        }
    }

    async fn stop_stale_streams(&self, active_run_ids: &HashSet<i64>) {
        lock_run_set(&self.suppressed_draft_runs).retain(|run_id| active_run_ids.contains(run_id));
        lock_run_set(&self.native_stop_runs).retain(|run_id| active_run_ids.contains(run_id));
        let stale = {
            let mut streams = lock_draft_streams(&self.draft_streams);
            let stale_ids: Vec<i64> = streams
                .keys()
                .filter(|run_id| !active_run_ids.contains(run_id))
                .copied()
                .collect();
            stale_ids
                .into_iter()
                .filter_map(|run_id| streams.remove(&run_id))
                .collect::<Vec<_>>()
        };
        for handle in stale {
            handle.stop().await;
            tracing::debug!("stopped stale streaming draft after reconciliation");
        }
    }

    /// Handles one OpenCode SSE event.
    ///
    /// Permission events drive the one-time confirmation UI; streaming
    /// text/tool events update ephemeral drafts for active runs; terminal
    /// execution events finalize active runs; unknown, form (Phase 3.2), and
    /// unrelated events are ignored at debug level without logging payloads.
    pub async fn handle_server_event(
        self: &Arc<Self>,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        let result = self.handle_server_event_inner(event).await;
        #[cfg(test)]
        self.auto_drain_outbox().await;
        result
    }

    async fn handle_server_event_inner(
        self: &Arc<Self>,
        event: &ServerEvent,
    ) -> Result<(), RuntimeError> {
        if is_streaming_event_kind(&event.kind) {
            self.handle_streaming_event(event).await?;
            return Ok(());
        }
        match event.kind.as_str() {
            "permission.asked" => return self.handle_permission_asked_event(event).await,
            "permission.replied" => return self.handle_permission_replied_event(event).await,
            "form.created" => return self.handle_form_created_event(event).await,
            "form.replied" => return self.handle_form_replied_event(event).await,
            "form.cancelled" => return self.handle_form_cancelled_event(event).await,
            kind if kind.starts_with("form.") => {
                tracing::debug!(kind, "ignored unknown OpenCode form event");
                return Ok(());
            }
            _ => {}
        }
        let target = match event.kind.as_str() {
            "session.execution.succeeded" => Some(RunStatus::Done),
            "session.execution.failed" => Some(RunStatus::Failed),
            "session.execution.interrupted" => Some(RunStatus::Aborted),
            _ => None,
        };
        let Some(target) = target else {
            tracing::debug!(kind = %event.kind, "ignored OpenCode event");
            return Ok(());
        };
        let Some(session_id) = session_id_from_event(event) else {
            tracing::debug!(kind = %event.kind, "OpenCode execution event has no session id");
            return Ok(());
        };
        let active_run = { lock_store(&self.store).active_run(session_id)? };
        let Some(run) = active_run else {
            tracing::debug!(
                kind = %event.kind,
                session_id,
                "OpenCode event for session without an active run ignored"
            );
            return Ok(());
        };
        if !self.try_begin_finalization(run.id) {
            tracing::debug!(
                run_id = run.id,
                kind = %event.kind,
                "run is already being finalized; ignoring duplicate event"
            );
            return Ok(());
        }

        let result = if target == RunStatus::Done {
            match self.opencode.session_messages(session_id).await {
                Ok(messages) => {
                    let outcome = classify_turn(&messages, run.prompt_message_id.as_deref());
                    if matches!(outcome, RunOutcome::Incomplete) {
                        // A stale/duplicate success event for an earlier turn
                        // can arrive after a queued prompt started a new active
                        // run. Leave the active run untouched for a real event
                        // or reconciliation instead of failing it.
                        tracing::debug!(
                            run_id = run.id,
                            session_id,
                            "success event does not match a completed active turn; leaving run active"
                        );
                        Ok(())
                    } else {
                        self.apply_outcome(&run, outcome).await
                    }
                }
                Err(error) => {
                    tracing::warn!(
                        run_id = run.id,
                        session_id,
                        error = %error,
                        "failed to fetch session messages for completed run; leaving run active for reconciliation"
                    );
                    Ok(())
                }
            }
        } else {
            let notice = if target == RunStatus::Aborted {
                RUN_ABORTED_NOTICE
            } else {
                RUN_FAILED_NOTICE
            };
            self.fail_or_abort_run(&run, target, notice).await
        };
        self.end_finalization(run.id);
        result
    }

    /// Reconciles all active runs with the OpenCode backend.
    ///
    /// Called on every SSE (re)connect and after a daemon restart. Active
    /// sessions remain untouched; runs whose session is no longer active in
    /// OpenCode are finalized from session messages. Reconciliation never
    /// re-sends the active prompt (no automatic prompt replay); after a
    /// reconciled run reaches a terminal state, the same queue-continuation
    /// helper as the SSE path may dispatch a locally queued follow-up prompt
    /// once, if one exists.
    pub async fn reconcile(self: &Arc<Self>) -> Result<(), RuntimeError> {
        let result = self.reconcile_inner().await;
        #[cfg(test)]
        self.auto_drain_outbox().await;
        result
    }

    async fn reconcile_inner(self: &Arc<Self>) -> Result<(), RuntimeError> {
        self.reconcile_stale_message_actions().await?;
        self.reconcile_server_confirmations().await?;
        self.reconcile_form_actions().await?;
        self.reconcile_permission_actions().await?;
        let active_runs = lock_store(&self.store).active_runs()?;
        let active_run_ids: HashSet<i64> = active_runs.iter().map(|run| run.id).collect();
        self.stop_stale_streams(&active_run_ids).await;
        let mut runs: Vec<RunRecord> = Vec::new();
        for run in active_runs {
            if self.is_in_flight(&run.session_id) {
                continue;
            }
            let state = {
                let store = lock_store(&self.store);
                store.outbox_run_state(run.id)?
            };
            if !state.is_empty() {
                if !state.has_active() {
                    self.handle_outbox_run_changed(run.id).await?;
                }
                continue;
            }
            runs.push(run);
        }
        if runs.is_empty() {
            return Ok(());
        }
        let active_sessions = match self.opencode.active_sessions().await {
            Ok(sessions) => sessions,
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    "OpenCode active-session query failed; skipping reconciliation"
                );
                return Ok(());
            }
        };
        for run in runs {
            if active_sessions.iter().any(|id| id == &run.session_id) {
                continue;
            }
            if !self.try_begin_finalization(run.id) {
                tracing::debug!(
                    run_id = run.id,
                    "run is already being finalized; skipping reconciliation pass for it"
                );
                continue;
            }
            let result = match self.opencode.session_messages(&run.session_id).await {
                Ok(messages) => {
                    let outcome = classify_turn(&messages, run.prompt_message_id.as_deref());
                    self.apply_outcome(&run, outcome).await
                }
                Err(error) => {
                    tracing::warn!(
                        run_id = run.id,
                        session_id = %run.session_id,
                        error = %error,
                        "failed to fetch session messages during reconciliation"
                    );
                    Ok(())
                }
            };
            self.end_finalization(run.id);
            result?;
        }
        Ok(())
    }

    async fn apply_outcome(
        &self,
        run: &RunRecord,
        outcome: RunOutcome,
    ) -> Result<(), RuntimeError> {
        match outcome {
            RunOutcome::Succeeded(Some(text)) => {
                self.stop_streaming(run.id).await;
                if !self.run_is_active(run.id)? {
                    tracing::debug!(
                        run_id = run.id,
                        "run is no longer active; skipping final delivery"
                    );
                    return Ok(());
                }
                if text.is_empty() {
                    return self
                        .fail_or_abort_run(run, RunStatus::Failed, RUN_NO_ANSWER_NOTICE)
                        .await;
                }
                match self.send_assistant_answer(run.id, run.chat_id, &text).await {
                    Ok(()) => {
                        tracing::info!(
                            run_id = run.id,
                            chat_id = run.chat_id,
                            "final answer enqueued in outbox"
                        );
                        self.handle_outbox_run_changed(run.id).await?;
                    }
                    Err(error) => {
                        tracing::warn!(
                            run_id = run.id,
                            chat_id = run.chat_id,
                            error = %error,
                            "failed to enqueue final answer; leaving run active for reconciliation"
                        );
                    }
                }
                Ok(())
            }
            RunOutcome::Succeeded(None) => {
                self.fail_or_abort_run(run, RunStatus::Failed, RUN_NO_ANSWER_NOTICE)
                    .await
            }
            RunOutcome::Failed => {
                self.fail_or_abort_run(run, RunStatus::Failed, RUN_FAILED_NOTICE)
                    .await
            }
            RunOutcome::Aborted => {
                self.fail_or_abort_run(run, RunStatus::Aborted, RUN_ABORTED_NOTICE)
                    .await
            }
            RunOutcome::Incomplete => {
                self.fail_or_abort_run(
                    run,
                    RunStatus::Failed,
                    RUN_ENDED_WITHOUT_FINAL_ANSWER_NOTICE,
                )
                .await
            }
        }
    }

    async fn fail_or_abort_run(
        &self,
        run: &RunRecord,
        target: RunStatus,
        notice: &str,
    ) -> Result<(), RuntimeError> {
        self.stop_streaming(run.id).await;
        let changed = self.transition_run(run.id, target)?;
        if !changed {
            return Ok(());
        }
        tracing::info!(
            run_id = run.id,
            chat_id = run.chat_id,
            status = target.as_str(),
            "run finalized"
        );
        self.clear_session_ui_actions(&run.session_id).await;
        if let Err(error) = self.enqueue_run_notice(run, notice) {
            tracing::warn!(
                run_id = run.id,
                chat_id = run.chat_id,
                error = %error,
                "failed to enqueue run notice; starting next queued prompt"
            );
            self.start_next_queued_if_idle(&run.session_id).await?;
        }
        Ok(())
    }

    /// Called by the outbox worker after a final-answer or run-notice row
    /// reaches a terminal state.
    pub(crate) async fn on_outbox_item_finished(&self, run_id: i64) -> Result<(), RuntimeError> {
        let run = { lock_store(&self.store).get_run(run_id)? };
        let Some(run) = run else {
            return Ok(());
        };
        if run.status.is_active() {
            return self.handle_outbox_run_changed(run_id).await;
        }
        let active = {
            let store = lock_store(&self.store);
            store.active_outbox_count_for_run(run_id)?
        };
        if active == 0 {
            self.start_next_queued_if_idle(&run.session_id).await?;
        }
        Ok(())
    }

    /// Finalizes an active run from its durable final-answer outbox state.
    ///
    /// Does nothing while any final-answer row is pending/sending, marks the
    /// run Done only after all rows are delivered (or superseded by delivered
    /// fallback chunks), and marks it Failed honestly when a row permanently
    /// failed while enqueuing one terminal run notice. Queued next prompts start
    /// only after terminal outbox delivery/cleanup.
    pub(crate) async fn handle_outbox_run_changed(&self, run_id: i64) -> Result<(), RuntimeError> {
        let run = { lock_store(&self.store).get_run(run_id)? };
        let Some(run) = run else {
            return Ok(());
        };
        if !run.status.is_active() {
            return Ok(());
        }
        let state = {
            let store = lock_store(&self.store);
            store.outbox_run_state(run_id)?
        };
        if state.is_empty() || state.has_active() {
            return Ok(());
        }
        if state.failed > 0 {
            self.stop_streaming(run.id).await;
            let changed = self.transition_run(run.id, RunStatus::Failed)?;
            if !changed {
                return Ok(());
            }
            tracing::warn!(
                run_id = run.id,
                chat_id = run.chat_id,
                failed_rows = state.failed,
                "final answer delivery failed permanently; marking run failed"
            );
            self.clear_session_ui_actions(&run.session_id).await;
            if let Err(error) = self.enqueue_run_notice(&run, FINAL_ANSWER_DELIVERY_FAILED_NOTICE) {
                tracing::warn!(
                    run_id = run.id,
                    chat_id = run.chat_id,
                    error = %error,
                    "failed to enqueue final answer failure notice; starting next queued prompt"
                );
                self.start_next_queued_if_idle(&run.session_id).await?;
            }
            return Ok(());
        }
        if state.done > 0 {
            self.stop_streaming(run.id).await;
            let changed = self.transition_run(run.id, RunStatus::Done)?;
            tracing::info!(
                run_id = run.id,
                chat_id = run.chat_id,
                changed,
                delivered_rows = state.done,
                "final answer delivered via outbox"
            );
            if changed {
                self.clear_session_ui_actions(&run.session_id).await;
                self.start_next_queued_if_idle(&run.session_id).await?;
            }
        }
        Ok(())
    }

    fn transition_run(&self, run_id: i64, target: RunStatus) -> Result<bool, StoreError> {
        let now = self.now();
        let changed = {
            let store = lock_store(&self.store);
            let Some(run) = store.get_run(run_id)? else {
                return Ok(false);
            };
            if run.status.is_terminal() {
                return Ok(false);
            }
            if run.status == RunStatus::AwaitingInput
                && target == RunStatus::Done
                && !store.transition_run(run_id, RunStatus::Running, now)?
            {
                return Ok(false);
            }
            match store.transition_run(run_id, target, now) {
                Ok(changed) => changed,
                Err(StoreError::InvalidRunTransition { from, to }) => {
                    tracing::debug!(
                        run_id,
                        from = %from,
                        to = %to,
                        "skipping invalid run transition"
                    );
                    false
                }
                Err(error) => return Err(error),
            }
        };
        if changed && target.is_terminal() {
            lock_run_set(&self.suppressed_draft_runs).remove(&run_id);
            lock_run_set(&self.native_stop_runs).remove(&run_id);
        }
        Ok(changed)
    }

    fn claim_native_stop(&self, run_id: i64) -> bool {
        lock_run_set(&self.native_stop_runs).insert(run_id)
    }

    fn run_is_active(&self, run_id: i64) -> Result<bool, StoreError> {
        let store = lock_store(&self.store);
        Ok(store
            .get_run(run_id)?
            .is_some_and(|run| run.status.is_active()))
    }

    fn mark_in_flight(&self, session_id: &str) {
        lock_session_set(&self.in_flight_prompts).insert(session_id.to_owned());
    }

    fn clear_in_flight(&self, session_id: &str) {
        lock_session_set(&self.in_flight_prompts).remove(session_id);
    }

    fn is_in_flight(&self, session_id: &str) -> bool {
        lock_session_set(&self.in_flight_prompts).contains(session_id)
    }

    fn mark_canceling(&self, session_id: &str) {
        lock_session_set(&self.canceling_sessions).insert(session_id.to_owned());
    }

    fn clear_canceling(&self, session_id: &str) {
        lock_session_set(&self.canceling_sessions).remove(session_id);
    }

    fn is_canceling(&self, session_id: &str) -> bool {
        lock_session_set(&self.canceling_sessions).contains(session_id)
    }

    fn try_begin_finalization(&self, run_id: i64) -> bool {
        lock_run_set(&self.finalizing_runs).insert(run_id)
    }

    fn end_finalization(&self, run_id: i64) {
        lock_run_set(&self.finalizing_runs).remove(&run_id);
    }
}

pub(crate) fn lock_store(store: &Mutex<Store>) -> MutexGuard<'_, Store> {
    store.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_queue_start(lock: &Mutex<()>) -> MutexGuard<'_, ()> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_session_set(set: &Mutex<HashSet<String>>) -> MutexGuard<'_, HashSet<String>> {
    set.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_run_set(set: &Mutex<HashSet<i64>>) -> MutexGuard<'_, HashSet<i64>> {
    set.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_expiry_tasks(
    tasks: &Mutex<HashMap<String, AbortHandle>>,
) -> MutexGuard<'_, HashMap<String, AbortHandle>> {
    tasks.lock().unwrap_or_else(PoisonError::into_inner)
}

fn lock_draft_streams(
    streams: &Mutex<HashMap<i64, DraftHandle>>,
) -> MutexGuard<'_, HashMap<i64, DraftHandle>> {
    streams.lock().unwrap_or_else(PoisonError::into_inner)
}

fn opencode_error_fields(error: &OpencodeError) -> (&'static str, Option<u16>) {
    match error {
        OpencodeError::InvalidBaseUrl => ("invalid_base_url", None),
        OpencodeError::InvalidTimeout => ("invalid_timeout", None),
        OpencodeError::InvalidRequest(_) => ("invalid_request", None),
        OpencodeError::Transport(_) => ("transport", None),
        OpencodeError::Api { status, .. } => ("api", Some(*status)),
        OpencodeError::InvalidResponse(_) => ("invalid_response", None),
        OpencodeError::VersionMismatch { .. } => ("version_mismatch", None),
    }
}

fn is_streaming_event_kind(kind: &str) -> bool {
    matches!(
        kind,
        "session.text.started"
            | "session.text.delta"
            | "session.text.ended"
            | "session.tool.input.started"
            | "session.tool.input.ended"
            | "session.tool.called"
            | "session.tool.progress"
            | "session.tool.success"
            | "session.tool.failed"
    )
}

fn new_queued_prompt_from_record(queued: &QueuedPrompt) -> NewQueuedPrompt {
    NewQueuedPrompt {
        chat_id: queued.chat_id,
        session_id: queued.session_id.clone(),
        prompt_text: queued.prompt_text.clone(),
        prompt_message_id: queued.prompt_message_id.clone(),
        priority: queued.priority,
        created_at: queued.created_at,
        attachments: queued.attachments.clone(),
    }
}

enum QueuedMedia {
    Plain,
    Images(Vec<ImageAttachment>),
    Pdf(PdfAttachment),
    Voice(VoiceAttachment),
    Unsupported,
}

fn classify_queued_media(attachments: &[MediaAttachment]) -> QueuedMedia {
    match attachments {
        [] => QueuedMedia::Plain,
        [MediaAttachment::Pdf(pdf)] => QueuedMedia::Pdf(pdf.clone()),
        [MediaAttachment::Voice(voice)] => QueuedMedia::Voice(voice.clone()),
        items
            if !items.is_empty()
                && items
                    .iter()
                    .all(|item| matches!(item, MediaAttachment::Image(_))) =>
        {
            QueuedMedia::Images(items.iter().map(|item| item.as_image().clone()).collect())
        }
        _ => QueuedMedia::Unsupported,
    }
}

fn is_image_attachment_list(attachments: &[MediaAttachment]) -> bool {
    !attachments.is_empty()
        && attachments
            .iter()
            .all(|item| matches!(item, MediaAttachment::Image(_)))
}

fn stored_media_attachments(images: &[ImageAttachment]) -> Vec<MediaAttachment> {
    images.iter().cloned().map(MediaAttachment::Image).collect()
}

fn message_attachment_from_metadata(attachments: &[MediaAttachment]) -> Option<MessageAttachment> {
    match attachments {
        [] => None,
        [MediaAttachment::Image(single)] => Some(MessageAttachment::Image(single.clone())),
        [MediaAttachment::Pdf(pdf)] => Some(MessageAttachment::Pdf(pdf.clone())),
        [MediaAttachment::Voice(voice)] => Some(MessageAttachment::Voice(voice.clone())),
        items
            if items
                .iter()
                .all(|item| matches!(item, MediaAttachment::Image(_))) =>
        {
            Some(MessageAttachment::Album(
                items.iter().map(|item| item.as_image().clone()).collect(),
            ))
        }
        _ => Some(MessageAttachment::Unsupported),
    }
}

fn voice_metadata_refusal(voice: &VoiceAttachment) -> Option<&'static str> {
    if !voice.is_valid() {
        return Some(ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY);
    }
    if voice.is_oversized() {
        return Some(VOICE_TOO_LARGE_REPLY);
    }
    None
}

fn pdf_metadata_refusal(pdf: &PdfAttachment) -> Option<&'static str> {
    if !pdf.is_valid() {
        return Some(ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY);
    }
    if pdf.is_oversized() {
        return Some(PDF_TOO_LARGE_REPLY);
    }
    None
}

fn media_metadata_refusal(images: &[ImageAttachment], is_album: bool) -> Option<&'static str> {
    if is_album {
        match validate_album_images(images) {
            Ok(()) => None,
            Err(AlbumValidationError::InvalidCount) => {
                if images.len() > MAX_ALBUM_IMAGES {
                    Some(ALBUM_TOO_MANY_IMAGES_REPLY)
                } else {
                    Some(ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY)
                }
            }
            Err(AlbumValidationError::InvalidItem) => Some(ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY),
            Err(AlbumValidationError::TooLarge) => Some(ALBUM_TOO_LARGE_REPLY),
        }
    } else {
        let Some(attachment) = images.first() else {
            return Some(ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY);
        };
        if images.len() != 1 || !attachment.is_valid() {
            return Some(ONLY_TEXT_AND_IMAGES_SUPPORTED_REPLY);
        }
        if attachment.is_oversized() {
            return Some(IMAGE_TOO_LARGE_REPLY);
        }
        None
    }
}

fn render_album_metadata_summary(images: &[ImageAttachment]) -> String {
    images
        .iter()
        .enumerate()
        .map(|(index, image)| format!("Image {}: {}", index + 1, image.metadata_summary()))
        .collect::<Vec<_>>()
        .join("\n")
}

fn append_telegram_marker(text: String, mode: ChatMode) -> String {
    if mode == ChatMode::Bridge {
        format!("{text}\n{TELEGRAM_ORIGIN_MARKER}")
    } else {
        text
    }
}

fn build_pdf_prompt_request(
    prompt_id: String,
    caption: &str,
    prepared: &PreparedPdf,
    mode: ChatMode,
) -> PromptRequest {
    let base = if caption.trim().is_empty() {
        PDF_PROMPT_FALLBACK_TEXT
    } else {
        caption
    };
    let text = format!(
        "{base}\n\n{PDF_TEXT_BEGIN_DELIMITER}\n{}\n{PDF_TEXT_END_DELIMITER}",
        prepared.text
    );
    PromptRequest {
        id: Some(prompt_id),
        text: append_telegram_marker(text, mode),
        delivery: Delivery::Queue,
        resume: Some(true),
        files: Vec::new(),
    }
}

fn build_voice_prompt_request(
    prompt_id: String,
    transcript: String,
    mode: ChatMode,
) -> PromptRequest {
    PromptRequest {
        id: Some(prompt_id),
        text: append_telegram_marker(transcript, mode),
        delivery: Delivery::Queue,
        resume: Some(true),
        files: Vec::new(),
    }
}

fn build_media_prompt_request(
    prompt_id: String,
    caption: &str,
    prepared: &PreparedMedia,
    mode: ChatMode,
) -> PromptRequest {
    let fallback = if prepared.is_album {
        ALBUM_PROMPT_FALLBACK_TEXT
    } else {
        IMAGE_PROMPT_FALLBACK_TEXT
    };
    let text = if caption.trim().is_empty() {
        fallback.to_owned()
    } else {
        caption.to_owned()
    };
    let files = prepared
        .images
        .iter()
        .enumerate()
        .map(|(index, image)| {
            if prepared.is_album {
                PromptInputFile::image_from_bytes_numbered(image.mime, &image.bytes, index + 1)
            } else {
                PromptInputFile::image_from_bytes(image.mime, &image.bytes)
            }
        })
        .collect();
    PromptRequest {
        id: Some(prompt_id),
        text: append_telegram_marker(text, mode),
        delivery: Delivery::Queue,
        resume: Some(true),
        files,
    }
}

fn telegram_error_kind(error: &TelegramError) -> &'static str {
    match error {
        TelegramError::Request(_) => "request",
        TelegramError::Api { .. } => "api",
        TelegramError::InvalidResponse(_) => "invalid_response",
        TelegramError::InvalidBaseUrl => "invalid_base_url",
        TelegramError::InvalidRequest(_) => "invalid_request",
        TelegramError::FileTooLarge => "file_too_large",
    }
}

pub(crate) fn is_html_parse_rejection(error: &TelegramError) -> bool {
    match error {
        TelegramError::Api {
            error_code,
            description,
            ..
        } if *error_code == 400 => {
            let description = description.to_ascii_lowercase();
            ["parse", "entit", "tag", "html"]
                .iter()
                .any(|needle| description.contains(needle))
        }
        _ => false,
    }
}

fn status_label(status: RunStatus) -> &'static str {
    match status {
        RunStatus::Running => "running",
        RunStatus::AwaitingInput => "awaiting input",
        RunStatus::Done => "done",
        RunStatus::Failed => "failed",
        RunStatus::Aborted => "aborted",
    }
}

fn session_id_from_event(event: &ServerEvent) -> Option<&str> {
    event
        .data
        .get("sessionID")
        .and_then(Value::as_str)
        .filter(|session_id| !session_id.is_empty())
        .or_else(|| {
            event
                .durable
                .as_ref()
                .and_then(|durable| durable.get("aggregateID"))
                .and_then(Value::as_str)
                .filter(|session_id| !session_id.is_empty())
        })
}

/// Classifies the newest turn in an OpenCode message list (newest-first).
///
/// The turn is the prefix of messages before the newest `user` message. When
/// `expected_prompt_id` is set, the newest `user` message must exist and carry
/// that client prompt ID, so an older completed turn is never mistaken for the
/// result of a newer run that was never delivered. A terminal `idle` outcome
/// decides success/failure/interruption; otherwise assistant error/finish
/// metadata is inspected, and a partial assistant message without a terminal
/// marker is classified as incomplete.
pub(crate) fn classify_turn(
    messages: &[SessionMessage],
    expected_prompt_id: Option<&str>,
) -> RunOutcome {
    let user_index = messages.iter().position(|message| message.kind == "user");
    if let Some(expected) = expected_prompt_id {
        let Some(user_index) = user_index else {
            return RunOutcome::Incomplete;
        };
        if messages[user_index].id != expected {
            return RunOutcome::Incomplete;
        }
    }
    let turn_end = user_index.unwrap_or(messages.len());
    let turn = &messages[..turn_end];

    if let Some(idle) = turn.iter().find(|message| message.kind == "idle") {
        return match idle.outcome.as_deref() {
            Some("succeeded") => RunOutcome::Succeeded(assistant_text(turn)),
            Some("interrupted") => RunOutcome::Aborted,
            Some("failed") => RunOutcome::Failed,
            _ => RunOutcome::Failed,
        };
    }

    for message in turn.iter().filter(|message| message.kind == "assistant") {
        if let Some(error) = &message.error {
            return if error.kind == "aborted" {
                RunOutcome::Aborted
            } else {
                RunOutcome::Failed
            };
        }
        if message.finish.as_deref() == Some("error") {
            return RunOutcome::Failed;
        }
    }

    if turn
        .iter()
        .any(|message| message.kind == "assistant" && message.finish.is_some())
    {
        return RunOutcome::Succeeded(assistant_text(turn));
    }

    RunOutcome::Incomplete
}

struct PermissionMessage {
    plain: String,
    html: String,
}

fn render_permission_request_message(
    request: &PermissionRequest,
    directory: Option<&str>,
) -> PermissionMessage {
    let mut plain = String::from("Permission request\n");
    let mut html = String::from("<b>Permission request</b>\n");
    plain.push_str(&format!("Action: {}\n", request.action));
    html.push_str(&format!(
        "Action: <code>{}</code>\n",
        escape_html_text(&request.action)
    ));
    if let Some(directory) = directory {
        plain.push_str(&format!("Working directory: {directory}\n"));
        html.push_str(&format!(
            "Working directory: <code>{}</code>\n",
            escape_html_text(directory)
        ));
    }
    if request.resources.is_empty() {
        plain.push_str("Resources: (none reported)\n");
        html.push_str("Resources: (none reported)\n");
    } else {
        let multiple = request.resources.len() > 1;
        for (index, resource) in request.resources.iter().enumerate() {
            let label = if multiple {
                format!("Resource {}:", index + 1)
            } else if request.action == "shell" {
                "Command:".to_owned()
            } else {
                "Resource:".to_owned()
            };
            plain.push_str(&format!("{label}\n{resource}\n"));
            html.push_str(&format!(
                "{label}\n<pre>{}</pre>\n",
                escape_html_text(resource)
            ));
        }
    }
    if request.save.is_empty() {
        plain.push_str("Always rule(s): (none reported)\n");
        html.push_str("Always rule(s): (none reported)\n");
    } else {
        plain.push_str("Always rule(s):\n");
        html.push_str("Always rule(s):\n");
        for pattern in &request.save {
            let rule = format!("Always allow: {} {pattern}", request.action);
            plain.push_str(&format!("{rule}\n"));
            html.push_str(&format!("<pre>{}</pre>\n", escape_html_text(&rule)));
        }
    }
    if let Some(metadata) = &request.metadata
        && !metadata.is_null()
        && let Ok(rendered) = serde_json::to_string_pretty(metadata)
    {
        plain.push_str(&format!("Details:\n{rendered}\n"));
        html.push_str(&format!(
            "Details:\n<pre>{}</pre>\n",
            escape_html_text(&rendered)
        ));
    }
    PermissionMessage {
        plain: plain.trim_end().to_owned(),
        html: html.trim_end().to_owned(),
    }
}

fn render_permission_rule_message(permission: &PendingPermission) -> PermissionMessage {
    let mut plain = String::from(
        "Confirm Always rule\nOpenCode will save the following rule(s) for the current project:\n",
    );
    let mut html = String::from(
        "<b>Confirm Always rule</b>\nOpenCode will save the following rule(s) for the current project:\n",
    );
    if permission.save.is_empty() {
        let line = "(OpenCode reported no saved rule pattern for this request.)";
        plain.push_str(line);
        html.push_str(line);
    } else {
        for pattern in &permission.save {
            let rule = format!("Always allow: {} {pattern}", permission.action);
            plain.push_str(&format!("{rule}\n"));
            html.push_str(&format!("<pre>{}</pre>\n", escape_html_text(&rule)));
        }
    }
    PermissionMessage {
        plain: plain.trim_end().to_owned(),
        html: html.trim_end().to_owned(),
    }
}

fn permission_message_too_long(message: &PermissionMessage) -> bool {
    utf16_len(&message.html) > PERMISSION_SAFE_MESSAGE_UTF16_UNITS
        || utf16_len(&message.plain) > PERMISSION_SAFE_MESSAGE_UTF16_UNITS
}

fn permission_callback_data(action: CallbackAction, key: &str) -> Result<String, StoreError> {
    action
        .callback_data(key)
        .map_err(|_| StoreError::InvalidData("invalid generated callback key"))
}

fn expected_kind_for_callback(action: CallbackAction) -> Option<&'static str> {
    match action {
        CallbackAction::Queue | CallbackAction::InterruptAndSend => {
            Some(PENDING_ACTION_KIND_BUSY_CHOICE)
        }
        CallbackAction::PermissionOnce
        | CallbackAction::PermissionAlways
        | CallbackAction::PermissionDeny => Some(PENDING_ACTION_KIND_PERMISSION_CHOICE),
        CallbackAction::PermissionAlwaysConfirm | CallbackAction::PermissionAlwaysDeny => {
            Some(PENDING_ACTION_KIND_PERMISSION_ALWAYS_CONFIRM)
        }
        CallbackAction::FormOption | CallbackAction::FormCancel => {
            Some(PENDING_ACTION_KIND_FORM_CHOICE)
        }
        CallbackAction::StaleMessageConfirm | CallbackAction::StaleMessageDiscard => {
            Some(PENDING_ACTION_KIND_STALE_MESSAGE)
        }
    }
}

fn stale_callback_data(action: CallbackAction, key: &str) -> Result<String, StoreError> {
    action
        .callback_data(key)
        .map_err(|_| StoreError::InvalidData("invalid generated callback key"))
}

fn render_stale_message_confirmation(text: &str, stale_message_secs: u64) -> String {
    format!(
        "<b>Stale message confirmation</b>\nThis message is older than {stale_message_secs} seconds and was not executed.\nSend it anyway?\n<pre>{}</pre>",
        escape_html_text(text)
    )
}

fn render_stale_image_confirmation(
    caption: &str,
    metadata: &str,
    stale_message_secs: u64,
) -> String {
    format!(
        "<b>Stale message confirmation</b>\nThis message is older than {stale_message_secs} seconds and was not executed.\nSend it anyway?\n{STALE_IMAGE_METADATA_PREFIX}{}\n<pre>{}</pre>",
        escape_html_text(metadata),
        escape_html_text(caption)
    )
}

fn render_stale_pdf_confirmation(caption: &str, metadata: &str, stale_message_secs: u64) -> String {
    format!(
        "<b>Stale message confirmation</b>\nThis message is older than {stale_message_secs} seconds and was not executed.\nSend it anyway?\n{STALE_PDF_METADATA_PREFIX}{}\n<pre>{}</pre>",
        escape_html_text(metadata),
        escape_html_text(caption)
    )
}

fn render_stale_voice_confirmation(
    caption: &str,
    metadata: &str,
    stale_message_secs: u64,
) -> String {
    format!(
        "<b>Stale message confirmation</b>\nThis message is older than {stale_message_secs} seconds and was not executed.\nSend it anyway?\n{STALE_VOICE_METADATA_PREFIX}{}\n<pre>{}</pre>",
        escape_html_text(metadata),
        escape_html_text(caption)
    )
}

fn render_stale_album_confirmation(
    caption: &str,
    metadata: &str,
    stale_message_secs: u64,
) -> String {
    format!(
        "<b>Stale message confirmation</b>\nThis message is older than {stale_message_secs} seconds and was not executed.\nSend it anyway?\n{STALE_ALBUM_METADATA_PREFIX}\n<pre>{}</pre>\n<pre>{}</pre>",
        escape_html_text(metadata),
        escape_html_text(caption)
    )
}

fn opencode_permission_decision(choice: PermissionDecisionChoice) -> PermissionDecision {
    match choice {
        PermissionDecisionChoice::Once => PermissionDecision::Once,
        PermissionDecisionChoice::Always => PermissionDecision::Always,
        PermissionDecisionChoice::Reject => PermissionDecision::Reject,
    }
}

fn permission_decision_for_action(action: CallbackAction) -> Option<PermissionDecision> {
    action
        .permission_decision()
        .map(opencode_permission_decision)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FormCancelApiOutcome {
    Cancelled,
    AlreadySettled,
    Failed,
}

impl FormCancelApiOutcome {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Cancelled => "cancelled",
            Self::AlreadySettled => "already_settled",
            Self::Failed => "failed",
        }
    }
}

struct RenderedFormMessage {
    plain: String,
    html: String,
}

fn form_info_is_pending(info: &FormInfo) -> bool {
    match &info.state {
        Some(state) => state.status == "pending",
        None => true,
    }
}

fn opencode_error_kind(error: &OpencodeError) -> &'static str {
    match error {
        OpencodeError::InvalidBaseUrl => "invalid_base_url",
        OpencodeError::InvalidTimeout => "invalid_timeout",
        OpencodeError::InvalidRequest(_) => "invalid_request",
        OpencodeError::Transport(_) => "transport",
        OpencodeError::Api { .. } => "api",
        OpencodeError::InvalidResponse(_) => "invalid_response",
        OpencodeError::VersionMismatch { .. } => "version_mismatch",
    }
}

fn opencode_error_http_status(error: &OpencodeError) -> Option<u16> {
    match error {
        OpencodeError::Api { status, .. } => Some(*status),
        _ => None,
    }
}

fn pending_form_fields(info: &FormInfo) -> Vec<PendingFormField> {
    info.fields
        .iter()
        .map(|field| PendingFormField {
            key: field.key.clone(),
            title: field.title.clone(),
            description: field.description.clone(),
            kind: field.kind.clone(),
            options: field
                .options
                .iter()
                .map(|option| PendingFormOption {
                    value: option.value.clone(),
                    label: option.label.clone(),
                    description: option.description.clone(),
                })
                .collect(),
            custom: field.custom,
        })
        .collect()
}

fn form_field_title(field: &PendingFormField, index: usize) -> String {
    if field.title.trim().is_empty() {
        format!("Question {}", index + 1)
    } else {
        field.title.clone()
    }
}

fn form_option_label(option: &PendingFormOption, index: usize) -> String {
    if !option.label.trim().is_empty() {
        option.label.clone()
    } else if !option.value.trim().is_empty() {
        option.value.clone()
    } else {
        format!("Option {}", index + 1)
    }
}

fn form_option_button_text(option: &PendingFormOption, index: usize) -> String {
    let raw = form_option_label(option, index);
    let collapsed = raw
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let trimmed = if collapsed.is_empty() {
        format!("Option {}", index + 1)
    } else {
        collapsed
    };
    let mut out = String::new();
    let mut bytes = 0usize;
    for character in trimmed.chars() {
        let len = character.len_utf8();
        if bytes + len > 56 {
            out.push('…');
            break;
        }
        out.push(character);
        bytes += len;
    }
    if out.is_empty() {
        format!("Option {}", index + 1)
    } else {
        out
    }
}

fn form_field_hint(field: &PendingFormField) -> &'static str {
    if field.options.is_empty() {
        "Answer with a free-text message."
    } else if field.custom {
        "Choose an option or reply with a free-text message."
    } else {
        "Choose one of the options."
    }
}

fn push_form_field_to_message(
    field: &PendingFormField,
    index: usize,
    plain: &mut String,
    html: &mut String,
) {
    let title = form_field_title(field, index);
    plain.push_str(&format!("{}. {title}\n", index + 1));
    html.push_str(&format!(
        "<b>{}. {}</b>\n",
        index + 1,
        escape_html_text(&title)
    ));
    if let Some(description) = field
        .description
        .as_deref()
        .filter(|description| !description.trim().is_empty())
    {
        plain.push_str(&format!("Description: {description}\n"));
        html.push_str(&format!("Description: {}\n", escape_html_text(description)));
    }
    if !field.kind.trim().is_empty() {
        plain.push_str(&format!("Type: {}\n", field.kind));
        html.push_str(&format!(
            "Type: <code>{}</code>\n",
            escape_html_text(&field.kind)
        ));
    }
    if !field.options.is_empty() {
        plain.push_str("Options:\n");
        html.push_str("Options:\n");
        for (option_index, option) in field.options.iter().enumerate() {
            let label = form_option_label(option, option_index);
            plain.push_str(&format!("- {label}"));
            html.push_str(&format!("- <b>{}</b>", escape_html_text(&label)));
            if let Some(description) = option
                .description
                .as_deref()
                .filter(|description| !description.trim().is_empty())
            {
                plain.push_str(&format!(" — {description}"));
                html.push_str(&format!(" — {}", escape_html_text(description)));
            }
            plain.push('\n');
            html.push('\n');
        }
    }
    let hint = form_field_hint(field);
    plain.push_str(&format!("{hint}\n"));
    html.push_str(&format!("{hint}\n"));
}

fn render_form_overview(form: &PendingForm) -> RenderedFormMessage {
    let title = if form.title.trim().is_empty() {
        "Form"
    } else {
        form.title.as_str()
    };
    let mut plain = format!("Form: {title}\n");
    let mut html = format!("<b>Form: {}</b>\n", escape_html_text(title));
    if form.fields.is_empty() {
        let line = "This form has no fields. Use Cancel to close it.";
        plain.push_str(line);
        plain.push('\n');
        html.push_str(line);
        html.push('\n');
    } else {
        for (index, field) in form.fields.iter().enumerate() {
            plain.push('\n');
            html.push('\n');
            push_form_field_to_message(field, index, &mut plain, &mut html);
        }
    }
    RenderedFormMessage {
        plain: plain.trim_end().to_owned(),
        html: html.trim_end().to_owned(),
    }
}

fn render_form_field_prompt(form: &PendingForm) -> RenderedFormMessage {
    let total = form.fields.len();
    let Some(field) = form.fields.get(form.current_field) else {
        let text = "This form has no answerable fields. Use Cancel to close it.";
        return RenderedFormMessage {
            plain: text.to_owned(),
            html: text.to_owned(),
        };
    };
    let index = form.current_field;
    let title = form_field_title(field, index);
    let mut plain = format!("Question {} of {total}\n{title}\n", index + 1);
    let mut html = format!(
        "<b>Question {} of {total}</b>\n<b>{}</b>\n",
        index + 1,
        escape_html_text(&title)
    );
    if let Some(description) = field
        .description
        .as_deref()
        .filter(|description| !description.trim().is_empty())
    {
        plain.push_str(&format!("Description: {description}\n"));
        html.push_str(&format!("Description: {}\n", escape_html_text(description)));
    }
    if !field.kind.trim().is_empty() {
        plain.push_str(&format!("Type: {}\n", field.kind));
        html.push_str(&format!(
            "Type: <code>{}</code>\n",
            escape_html_text(&field.kind)
        ));
    }
    if !field.options.is_empty() {
        plain.push_str("Options:\n");
        html.push_str("Options:\n");
        for (option_index, option) in field.options.iter().enumerate() {
            let label = form_option_label(option, option_index);
            plain.push_str(&format!("- {label}"));
            html.push_str(&format!("- <b>{}</b>", escape_html_text(&label)));
            if let Some(description) = option
                .description
                .as_deref()
                .filter(|description| !description.trim().is_empty())
            {
                plain.push_str(&format!(" — {description}"));
                html.push_str(&format!(" — {}", escape_html_text(description)));
            }
            plain.push('\n');
            html.push('\n');
        }
    }
    let hint = form_field_hint(field);
    plain.push_str(hint);
    html.push_str(hint);
    RenderedFormMessage {
        plain: plain.trim_end().to_owned(),
        html: html.trim_end().to_owned(),
    }
}

fn form_document_controls_prompt(form: &PendingForm) -> String {
    let total = form.fields.len();
    if total == 0 {
        return "The full form is attached above. Use Cancel to close it.".to_owned();
    }
    let index = form.current_field.min(total - 1);
    let Some(field) = form.fields.get(index) else {
        return "The full form is attached above. Use Cancel to close it.".to_owned();
    };
    let mut prompt = format!(
        "The full form is attached above. Answer question {} of {total}:",
        index + 1
    );
    if field.options.is_empty() {
        prompt.push_str(" Reply with a text message.");
    } else if field.custom {
        prompt.push_str(" Choose an option or reply with a text message.");
    } else {
        prompt.push_str(" Choose an option below.");
    }
    prompt
}

fn form_message_too_long(message: &RenderedFormMessage) -> bool {
    utf16_len(&message.html) > FORM_SAFE_MESSAGE_UTF16_UNITS
        || utf16_len(&message.plain) > FORM_SAFE_MESSAGE_UTF16_UNITS
}

fn build_form_keyboard(
    form: &PendingForm,
    key: &str,
) -> Result<Vec<Vec<InlineButton>>, StoreError> {
    let mut rows = Vec::new();
    if let Some(field) = form.fields.get(form.current_field) {
        for (index, option) in field.options.iter().enumerate() {
            let data = CallbackAction::form_option_callback_data(key, index)
                .map_err(|_| StoreError::InvalidData("invalid form option callback data"))?;
            rows.push(vec![InlineButton::new(
                form_option_button_text(option, index),
                data,
            )]);
        }
    }
    let cancel_data = CallbackAction::FormCancel
        .callback_data(key)
        .map_err(|_| StoreError::InvalidData("invalid form callback key"))?;
    rows.push(vec![InlineButton::new(
        FORM_CANCEL_BUTTON_TEXT,
        cancel_data,
    )]);
    Ok(rows)
}

/// Splits text into chunks of at most `max_chars` characters.
///
/// Splits only at UTF-8 character boundaries and prefers a newline near the
/// limit when one exists inside the window. Empty input returns no chunks.
pub fn split_message(text: &str, max_chars: usize) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let max_chars = max_chars.max(1);
    let mut chunks = Vec::new();
    let mut remaining = text;
    while !remaining.is_empty() {
        if remaining.chars().count() <= max_chars {
            chunks.push(remaining.to_owned());
            break;
        }
        let boundary = remaining
            .char_indices()
            .nth(max_chars)
            .map_or(remaining.len(), |(index, _)| index);
        let window = &remaining[..boundary];
        let split_at = window
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(boundary);
        chunks.push(remaining[..split_at].to_owned());
        remaining = &remaining[split_at..];
    }
    chunks
}

/// Placeholder title for a session without a usable title.
const UNTITLED_SESSION_TITLE: &str = "(untitled)";

/// Maps an alias save/list store error to a static reply without raw paths or
/// error details.
pub(crate) fn alias_save_store_reply(error: &StoreError) -> &'static str {
    match error {
        StoreError::InvalidInput(_) => ALIAS_CONFLICT_REPLY,
        _ => ALIAS_STORE_FAILED_REPLY,
    }
}

/// Maps an alias delete store error to a static reply.
pub(crate) fn unalias_store_reply(error: &StoreError) -> &'static str {
    match error {
        StoreError::InvalidInput(_) => UNALIAS_INVALID_ARGUMENT_REPLY,
        _ => UNALIAS_STORE_FAILED_REPLY,
    }
}

/// Maps an alias list store error to a static reply.
pub(crate) const fn aliases_list_store_reply(_error: &StoreError) -> &'static str {
    ALIASES_ERROR_REPLY
}

fn command_error_reply(error: CommandError) -> &'static str {
    match error {
        CommandError::UnknownCommand => UNKNOWN_COMMAND_REPLY,
        CommandError::UnexpectedArguments(CommandKind::Alias)
        | CommandError::MissingArgument(CommandKind::Alias) => ALIAS_USAGE_REPLY,
        CommandError::InvalidArgument(CommandKind::Alias) => ALIAS_INVALID_ARGUMENT_REPLY,
        CommandError::UnexpectedArguments(CommandKind::Unalias)
        | CommandError::MissingArgument(CommandKind::Unalias) => UNALIAS_USAGE_REPLY,
        CommandError::InvalidArgument(CommandKind::Unalias) => UNALIAS_INVALID_ARGUMENT_REPLY,
        CommandError::UnexpectedArguments(CommandKind::Project)
        | CommandError::MissingArgument(CommandKind::Project) => PROJECT_USAGE_REPLY,
        CommandError::InvalidArgument(CommandKind::Project) => PROJECT_INVALID_ARGUMENT_REPLY,
        CommandError::UnexpectedArguments(CommandKind::Resume)
        | CommandError::MissingArgument(CommandKind::Resume) => RESUME_USAGE_REPLY,
        CommandError::InvalidArgument(CommandKind::Resume) => RESUME_INVALID_ARGUMENT_REPLY,
        CommandError::UnexpectedArguments(CommandKind::Model)
        | CommandError::MissingArgument(CommandKind::Model) => MODEL_USAGE_REPLY,
        CommandError::InvalidArgument(CommandKind::Model) => MODEL_INVALID_ARGUMENT_REPLY,
        CommandError::UnexpectedArguments(CommandKind::Variant)
        | CommandError::MissingArgument(CommandKind::Variant) => VARIANT_USAGE_REPLY,
        CommandError::InvalidArgument(CommandKind::Variant) => VARIANT_INVALID_ARGUMENT_REPLY,
        CommandError::UnexpectedArguments(CommandKind::Mode)
        | CommandError::MissingArgument(CommandKind::Mode) => MODE_USAGE_REPLY,
        CommandError::InvalidArgument(CommandKind::Mode) => MODE_INVALID_ARGUMENT_REPLY,
        CommandError::UnexpectedArguments(_) => UNEXPECTED_ARGUMENTS_REPLY,
        CommandError::MissingArgument(_) | CommandError::InvalidArgument(_) => {
            UNKNOWN_COMMAND_REPLY
        }
    }
}

fn model_variant_ids(model: &ModelInfo) -> BTreeSet<&str> {
    model
        .variants
        .iter()
        .map(String::as_str)
        .filter(|variant| is_valid_model_variant(variant))
        .collect()
}

fn format_available_variants(variants: &BTreeSet<&str>) -> String {
    let mut text = variants
        .iter()
        .take(MODEL_VARIANT_LIST_LIMIT)
        .copied()
        .collect::<Vec<_>>()
        .join(", ");
    let remaining = variants.len().saturating_sub(MODEL_VARIANT_LIST_LIMIT);
    if remaining > 0 {
        text.push_str(&format!(", … (+{remaining} more)"));
    }
    text
}

fn validate_model_variant(model: &ModelInfo, requested: &str) -> Result<Option<String>, String> {
    if !is_valid_model_variant(requested) {
        return Err(VARIANT_INVALID_ARGUMENT_REPLY.to_owned());
    }
    if requested == DEFAULT_MODEL_VARIANT {
        return Ok(None);
    }
    let variants = model_variant_ids(model);
    if variants.is_empty() {
        return Err(VARIANT_NONE_AVAILABLE_REPLY.to_owned());
    }
    if variants.contains(requested) {
        return Ok(Some(requested.to_owned()));
    }
    Err(format!(
        "{VARIANT_UNKNOWN_PREFIX}{}{VARIANT_UNKNOWN_SUFFIX}",
        format_available_variants(&variants)
    ))
}

fn enabled_catalog_models(catalog: &[ModelInfo]) -> Vec<&ModelInfo> {
    let mut models: BTreeMap<(&str, &str), &ModelInfo> = BTreeMap::new();
    for model in catalog {
        if model.enabled == Some(false)
            || !is_valid_model_provider_id(&model.provider_id)
            || !is_valid_model_id(&model.model_id)
            || !is_valid_model_id(&model.id)
        {
            continue;
        }
        let key = (model.provider_id.as_str(), model.model_id.as_str());
        match models.get(&key) {
            Some(existing) if existing.id <= model.id => {}
            _ => {
                models.insert(key, model);
            }
        }
    }
    models.into_values().collect()
}

fn sanitize_model_name(name: Option<&str>) -> Option<String> {
    let raw = name?;
    let cleaned: String = raw
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return None;
    }
    if collapsed.chars().count() <= MODEL_NAME_MAX_CHARS {
        return Some(collapsed);
    }
    let mut truncated: String = collapsed.chars().take(MODEL_NAME_MAX_CHARS).collect();
    truncated = truncated.trim_end().to_owned();
    truncated.push('…');
    Some(truncated)
}

/// Returns the bounded short session-ID label (first 8 characters).
///
/// Valid session IDs are ASCII, so this is deterministic; it is used only for
/// safe display in lists, replies, and switch markers, never as an identifier.
pub fn short_session_id(session_id: &str) -> String {
    session_id
        .chars()
        .filter(|character| character.is_ascii_alphanumeric() || matches!(character, '_' | '-'))
        .take(SHORT_SESSION_ID_CHARS)
        .collect()
}

/// Builds the exact plain-text switch marker:
/// `─── переключено на <project> / <label> ───`.
///
/// The label prefers a validated alias, otherwise the bounded short session
/// ID, otherwise `none`. Only the trusted project name and safe labels are
/// included; paths, titles, and session content are never present.
pub fn switch_marker_text(
    project_name: &str,
    alias: Option<&str>,
    session_id: Option<&str>,
) -> String {
    let label = if let Some(alias) = alias.filter(|alias| !alias.is_empty()) {
        alias.to_owned()
    } else if let Some(session_id) = session_id.filter(|session_id| !session_id.is_empty()) {
        short_session_id(session_id)
    } else {
        SWITCH_MARKER_NONE_LABEL.to_owned()
    };
    format!("{SWITCH_MARKER_PREFIX}{project_name} / {label}{SWITCH_MARKER_SUFFIX}")
}

fn session_display_line(session_id: Option<&str>, alias: Option<&str>) -> String {
    match (session_id, alias) {
        (Some(session_id), Some(alias)) => format!("Session: {alias} ({session_id})"),
        (Some(session_id), None) => format!("Session: {session_id}"),
        (None, _) => "Session: none".to_owned(),
    }
}

fn session_matches_project(session: &Session, project_path: &Path) -> bool {
    session
        .location
        .as_ref()
        .is_some_and(|location| location.directory.as_os_str() == project_path.as_os_str())
}

fn session_in_list_for_project(session: &Session, project_path: &Path) -> bool {
    match &session.location {
        Some(location) => location.directory.as_os_str() == project_path.as_os_str(),
        // The list query is already directory-filtered by OpenCode; a missing
        // location is shown in the list but never accepted by /resume.
        None => true,
    }
}

fn sanitize_session_title(title: Option<&str>) -> String {
    let Some(raw) = title else {
        return UNTITLED_SESSION_TITLE.to_owned();
    };
    let cleaned: String = raw
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect();
    let collapsed = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.is_empty() {
        return UNTITLED_SESSION_TITLE.to_owned();
    }
    if collapsed.chars().count() <= SESSION_TITLE_MAX_CHARS {
        return collapsed;
    }
    let mut truncated: String = collapsed.chars().take(SESSION_TITLE_MAX_CHARS).collect();
    truncated = truncated.trim_end().to_owned();
    truncated.push('…');
    truncated
}

fn system_unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX)
        })
}
