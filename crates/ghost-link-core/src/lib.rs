//! Domain model and ports for GhostLink.
//!
//! This crate holds the run state machine, confirmation policy, and pure
//! business logic. It stays independent of Telegram, OpenCode, and SQLite so
//! it can be tested with fakes. Phase 1.1 adds the [`Redacted`] wrapper used
//! for secret values; Phase 2.1a adds pure ingress admission and Phase 2.1
//! command parsing in [`ingress`]; Phase 2.3a adds the pure run state machine
//! and prompt dispatch decisions in [`run`].

pub mod attachment;
pub mod ingress;
pub mod redact;
pub mod run;

pub use attachment::{
    AlbumValidationError, Attachment, AttachmentValidationError, ImageAttachment, ImageMime,
    MAX_ALBUM_BYTES, MAX_ALBUM_IMAGES, MAX_ATTACHMENT_FILE_ID_BYTES,
    MAX_ATTACHMENT_FILE_NAME_BYTES, MAX_IMAGE_ATTACHMENT_BYTES, MAX_IMAGE_REPORTED_FILE_SIZE,
    MAX_MEDIA_GROUP_ID_BYTES, MAX_PDF_ATTACHMENT_BYTES, MAX_PDF_PAGES, MAX_PDF_REPORTED_FILE_SIZE,
    MAX_PDF_TEXT_CHARS, MAX_TRANSCRIPT_CHARS, MAX_VOICE_ATTACHMENT_BYTES, MAX_VOICE_DURATION_SECS,
    MAX_VOICE_REPORTED_FILE_SIZE, MediaAttachment, MessageAttachment, OGG_MAGIC, OPUS_HEAD_MAGIC,
    OPUS_HEAD_SEARCH_BYTES, PDF_EXTRACT_TIMEOUT_SECS, PDF_MAGIC, PDF_MIME, PdfAttachment,
    VOICE_MIME, VoiceAttachment, contains_inline_payload_marker, has_ogg_opus_magic, has_pdf_magic,
    is_safe_attachment_file_name, is_valid_media_group_id, is_valid_telegram_file_id,
    sanitize_attachment_file_name, validate_album_images, validate_attachment,
    validate_pdf_attachment, validate_voice_attachment,
};
pub use ingress::{
    AcceptedCallback, AcceptedStoppedGeneration, AcceptedUpdate, Admission,
    CALLBACK_DATA_MAX_BYTES, CallbackAction, CallbackAdmission, CallbackDataError,
    CallbackQueryUpdate, CallbackRejectReason, ChatKind, Command, CommandError, CommandKind,
    CommandParse, DEFAULT_MODEL_VARIANT, MAX_ALIAS_CHARS, MAX_FORM_OPTION_INDEX,
    MAX_MODEL_ARG_CHARS, MAX_MODEL_ID_CHARS, MAX_MODEL_PROVIDER_CHARS, MAX_MODEL_VARIANT_CHARS,
    MAX_PROJECT_ARG_CHARS, MAX_SESSION_ID_CHARS, MessageUpdate, ModeArg,
    PENDING_ACTION_KEY_MAX_LEN, PENDING_ACTION_KEY_MIN_LEN, PermissionDecisionChoice, RejectReason,
    StoppedGenerationAdmission, StoppedGenerationRejectReason, StoppedGenerationUpdate,
    admit_callback, admit_stopped_generation, admit_update, is_message_stale, is_valid_alias,
    is_valid_model_arg, is_valid_model_id, is_valid_model_provider_id, is_valid_model_variant,
    is_valid_project_name_arg, is_valid_session_id, parse_command, parse_command_input,
    split_model_arg, split_model_reference,
};
pub use redact::Redacted;
pub use run::{
    BusyChoice, BusyChoiceRequired, DispatchState, ParseRunStatusError, PromptAction, RunStatus,
    RunTransitionError, decide_prompt_action,
};
