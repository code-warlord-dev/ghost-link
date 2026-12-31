//! Pure attachment metadata types and validation helpers.
//!
//! Incoming Telegram media attachments are represented by safe, bounded
//! metadata only. Raw bytes never enter this crate or the durable store; the
//! daemon validates the downloaded bytes by magic before building a transient
//! OpenCode request. Manual `Debug` implementations redact the Telegram file
//! ID and any filename so metadata cannot leak through formatting.

use std::fmt;

/// Maximum accepted size of one downloaded image attachment (10 MiB).
///
/// A 10 MiB image encodes to roughly 14 MB of base64, which stays below the
/// OpenCode prompt attachment limit (20 MB).
pub const MAX_IMAGE_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;
/// Fixed MIME type accepted for incoming PDF documents.
pub const PDF_MIME: &str = "application/pdf";
/// Maximum accepted size of one downloaded PDF document (10 MiB).
pub const MAX_PDF_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;
/// Upper bound for a Telegram-reported PDF `file_size` metadata value (1 GiB).
///
/// Values between [`MAX_PDF_ATTACHMENT_BYTES`] and this bound are retained so
/// the daemon can refuse them as oversized without downloading; larger values
/// are treated as malformed metadata.
pub const MAX_PDF_REPORTED_FILE_SIZE: u64 = 1024 * 1024 * 1024;
/// Maximum number of PDF pages processed by local text extraction.
pub const MAX_PDF_PAGES: usize = 100;
/// Maximum number of extracted PDF characters included in one prompt.
pub const MAX_PDF_TEXT_CHARS: usize = 100_000;
/// Timeout in seconds for local PDF text extraction.
pub const PDF_EXTRACT_TIMEOUT_SECS: u64 = 10;
/// Leading magic bytes of a PDF document.
pub const PDF_MAGIC: &[u8] = b"%PDF-";
/// Fixed MIME type accepted for incoming Telegram voice messages.
pub const VOICE_MIME: &str = "audio/ogg";
/// Maximum accepted size of one downloaded voice message (10 MiB).
pub const MAX_VOICE_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;
/// Upper bound for a Telegram-reported voice `file_size` metadata value (1 GiB).
///
/// Values between [`MAX_VOICE_ATTACHMENT_BYTES`] and this bound are retained
/// so the daemon can refuse them as oversized without downloading; larger
/// values are treated as malformed metadata.
pub const MAX_VOICE_REPORTED_FILE_SIZE: u64 = 1024 * 1024 * 1024;
/// Maximum accepted Telegram voice duration in seconds (5 minutes).
pub const MAX_VOICE_DURATION_SECS: u32 = 300;
/// Maximum number of characters accepted in one transient voice transcript.
pub const MAX_TRANSCRIPT_CHARS: usize = 20_000;
/// Leading Ogg container magic bytes.
pub const OGG_MAGIC: &[u8] = b"OggS";
/// Opus identification header signature expected inside the first 64 bytes.
pub const OPUS_HEAD_MAGIC: &[u8] = b"OpusHead";
/// Number of leading bytes searched for [`OPUS_HEAD_MAGIC`].
pub const OPUS_HEAD_SEARCH_BYTES: usize = 64;
/// Maximum number of images accepted in one Telegram media-group album.
pub const MAX_ALBUM_IMAGES: usize = 10;
/// Maximum total decoded byte size of one image album (30 MiB).
pub const MAX_ALBUM_BYTES: u64 = 30 * 1024 * 1024;
/// Maximum accepted length of a Telegram `media_group_id` in bytes.
pub const MAX_MEDIA_GROUP_ID_BYTES: usize = 128;
/// Upper bound for a Telegram-reported `file_size` metadata value (1 GiB).
///
/// Larger values are treated as malformed metadata; values between
/// [`MAX_IMAGE_ATTACHMENT_BYTES`] and this bound are retained so the daemon
/// can refuse them as oversized without downloading.
pub const MAX_IMAGE_REPORTED_FILE_SIZE: u64 = 1024 * 1024 * 1024;
/// Maximum accepted length of a Telegram `file_id` in bytes.
pub const MAX_ATTACHMENT_FILE_ID_BYTES: usize = 512;
/// Maximum accepted length of a sanitized attachment filename in bytes.
pub const MAX_ATTACHMENT_FILE_NAME_BYTES: usize = 255;

/// Canonical image MIME types accepted for incoming Telegram images.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ImageMime {
    /// JPEG (`image/jpeg`).
    Jpeg,
    /// PNG (`image/png`).
    Png,
    /// WebP (`image/webp`).
    WebP,
}

impl ImageMime {
    /// All supported image MIME types.
    pub const ALL: [Self; 3] = [Self::Jpeg, Self::Png, Self::WebP];

    /// Canonical MIME string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Jpeg => "image/jpeg",
            Self::Png => "image/png",
            Self::WebP => "image/webp",
        }
    }

    /// Safe filename extension used for the OpenCode attachment name.
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::WebP => "webp",
        }
    }

    /// Parses one of the three allowed image MIME strings.
    ///
    /// Matching is case-insensitive after trimming ASCII whitespace; all other
    /// MIME types are rejected.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        if value.eq_ignore_ascii_case("image/jpeg") {
            Some(Self::Jpeg)
        } else if value.eq_ignore_ascii_case("image/png") {
            Some(Self::Png)
        } else if value.eq_ignore_ascii_case("image/webp") {
            Some(Self::WebP)
        } else {
            None
        }
    }

    /// Derives the canonical image MIME from the leading magic bytes.
    ///
    /// Returns `None` for empty, truncated, or unknown payloads.
    pub fn from_magic(bytes: &[u8]) -> Option<Self> {
        if bytes.len() >= 3 && bytes[..3] == [0xFF, 0xD8, 0xFF] {
            Some(Self::Jpeg)
        } else if bytes.len() >= 8 && bytes[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        {
            Some(Self::Png)
        } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some(Self::WebP)
        } else {
            None
        }
    }

    /// Returns whether `bytes` have the magic signature for this MIME type.
    pub fn matches_magic(self, bytes: &[u8]) -> bool {
        Self::from_magic(bytes) == Some(self)
    }
}

/// Returns whether `bytes` start with the PDF magic signature (`%PDF-`).
pub fn has_pdf_magic(bytes: &[u8]) -> bool {
    bytes.starts_with(PDF_MAGIC)
}

/// Returns whether `bytes` look like an Ogg/Opus stream.
///
/// The payload must start with `OggS` and contain the complete `OpusHead`
/// identification header within the first [`OPUS_HEAD_SEARCH_BYTES`] bytes.
pub fn has_ogg_opus_magic(bytes: &[u8]) -> bool {
    if !bytes.starts_with(OGG_MAGIC) {
        return false;
    }
    let header = &bytes[..bytes.len().min(OPUS_HEAD_SEARCH_BYTES)];
    header
        .windows(OPUS_HEAD_MAGIC.len())
        .any(|window| window == OPUS_HEAD_MAGIC)
}

/// Safe metadata for one incoming image attachment.
///
/// The manual [`fmt::Debug`] implementation redacts `file_id` and `file_name`.
#[derive(Clone, PartialEq, Eq)]
pub struct ImageAttachment {
    /// Telegram `file_id` used with `getFile`; never logged.
    pub file_id: String,
    /// Expected MIME type from Telegram metadata (photo is always JPEG).
    pub mime: ImageMime,
    /// Optional Telegram-reported file size in bytes.
    pub file_size: Option<u64>,
    /// Optional sanitized original filename; never used as a filesystem path.
    pub file_name: Option<String>,
}

impl ImageAttachment {
    /// Returns whether the metadata fields satisfy all bounds.
    pub fn is_valid(&self) -> bool {
        is_valid_telegram_file_id(&self.file_id)
            && !contains_inline_payload_marker(&self.file_id)
            && self
                .file_size
                .is_none_or(|size| size > 0 && size <= MAX_IMAGE_REPORTED_FILE_SIZE)
            && self.file_name.as_deref().is_none_or(|name| {
                is_safe_attachment_file_name(name) && !contains_inline_payload_marker(name)
            })
    }

    /// Returns whether Telegram metadata already reports an oversized file.
    pub fn is_oversized(&self) -> bool {
        self.file_size
            .is_some_and(|size| size > MAX_IMAGE_ATTACHMENT_BYTES)
    }

    /// Safe human-readable metadata summary without `file_id` or filename.
    pub fn metadata_summary(&self) -> String {
        match self.file_size {
            Some(size) => format!("{} ({} bytes)", self.mime.as_str(), size),
            None => format!("{} (size unknown)", self.mime.as_str()),
        }
    }
}

impl fmt::Debug for ImageAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageAttachment")
            .field("file_id", &"[REDACTED]")
            .field("mime", &self.mime)
            .field("file_size", &self.file_size)
            .field("file_name", &self.file_name.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Safe metadata for one incoming PDF document attachment.
///
/// The MIME type is fixed to `application/pdf`. The manual [`fmt::Debug`]
/// implementation redacts `file_id` and `file_name`.
#[derive(Clone, PartialEq, Eq)]
pub struct PdfAttachment {
    /// Telegram `file_id` used with `getFile`; never logged.
    pub file_id: String,
    /// Optional Telegram-reported file size in bytes.
    pub file_size: Option<u64>,
    /// Optional sanitized original filename; never used as a filesystem path.
    pub file_name: Option<String>,
}

impl PdfAttachment {
    /// Fixed MIME type for PDF documents.
    pub const fn mime(&self) -> &'static str {
        PDF_MIME
    }

    /// Returns whether the metadata fields satisfy all PDF bounds.
    pub fn is_valid(&self) -> bool {
        is_valid_telegram_file_id(&self.file_id)
            && !contains_inline_payload_marker(&self.file_id)
            && self
                .file_size
                .is_none_or(|size| size > 0 && size <= MAX_PDF_REPORTED_FILE_SIZE)
            && self.file_name.as_deref().is_none_or(|name| {
                is_safe_attachment_file_name(name) && !contains_inline_payload_marker(name)
            })
    }

    /// Returns whether Telegram metadata already reports an oversized PDF.
    pub fn is_oversized(&self) -> bool {
        self.file_size
            .is_some_and(|size| size > MAX_PDF_ATTACHMENT_BYTES)
    }

    /// Safe human-readable metadata summary without `file_id` or filename.
    pub fn metadata_summary(&self) -> String {
        match self.file_size {
            Some(size) => format!("{PDF_MIME} ({size} bytes)"),
            None => format!("{PDF_MIME} (size unknown)"),
        }
    }

    /// Returns whether downloaded bytes satisfy the PDF magic signature.
    pub fn matches_magic(bytes: &[u8]) -> bool {
        has_pdf_magic(bytes)
    }
}

impl fmt::Debug for PdfAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PdfAttachment")
            .field("file_id", &"[REDACTED]")
            .field("mime", &PDF_MIME)
            .field("file_size", &self.file_size)
            .field("file_name", &self.file_name.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Safe metadata for one incoming Telegram voice message.
///
/// The MIME type is fixed to `audio/ogg`; there is no filename. The manual
/// [`fmt::Debug`] implementation redacts `file_id`.
#[derive(Clone, PartialEq, Eq)]
pub struct VoiceAttachment {
    /// Telegram `file_id` used with `getFile`; never logged.
    pub file_id: String,
    /// Optional Telegram-reported file size in bytes.
    pub file_size: Option<u64>,
    /// Telegram-reported voice duration in seconds (1–300).
    pub duration_secs: u32,
}

impl VoiceAttachment {
    /// Fixed MIME type for voice messages.
    pub const fn mime(&self) -> &'static str {
        VOICE_MIME
    }

    /// Returns whether the metadata fields satisfy all voice bounds.
    pub fn is_valid(&self) -> bool {
        is_valid_telegram_file_id(&self.file_id)
            && !contains_inline_payload_marker(&self.file_id)
            && self
                .file_size
                .is_none_or(|size| size > 0 && size <= MAX_VOICE_REPORTED_FILE_SIZE)
            && (1..=MAX_VOICE_DURATION_SECS).contains(&self.duration_secs)
    }

    /// Returns whether Telegram metadata already reports an oversized voice.
    pub fn is_oversized(&self) -> bool {
        self.file_size
            .is_some_and(|size| size > MAX_VOICE_ATTACHMENT_BYTES)
    }

    /// Safe human-readable metadata summary without `file_id`.
    pub fn metadata_summary(&self) -> String {
        match self.file_size {
            Some(size) => format!("{VOICE_MIME}, {}s ({size} bytes)", self.duration_secs),
            None => format!("{VOICE_MIME}, {}s (size unknown)", self.duration_secs),
        }
    }

    /// Returns whether downloaded bytes satisfy the Ogg/Opus magic check.
    pub fn matches_magic(bytes: &[u8]) -> bool {
        has_ogg_opus_magic(bytes)
    }
}

impl fmt::Debug for VoiceAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VoiceAttachment")
            .field("file_id", &"[REDACTED]")
            .field("mime", &VOICE_MIME)
            .field("file_size", &self.file_size)
            .field("duration_secs", &self.duration_secs)
            .finish()
    }
}

/// Validation failure for one media attachment metadata item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentValidationError {
    /// The metadata is malformed or outside allowed field bounds.
    Invalid,
    /// The reported or downloaded size exceeds the per-item limit.
    TooLarge,
}

/// Validates PDF attachment metadata against field and size bounds.
pub fn validate_pdf_attachment(
    attachment: &PdfAttachment,
) -> Result<(), AttachmentValidationError> {
    if !attachment.is_valid() {
        Err(AttachmentValidationError::Invalid)
    } else if attachment.is_oversized() {
        Err(AttachmentValidationError::TooLarge)
    } else {
        Ok(())
    }
}

/// Validates voice attachment metadata against field, duration, and size bounds.
pub fn validate_voice_attachment(
    attachment: &VoiceAttachment,
) -> Result<(), AttachmentValidationError> {
    if !attachment.is_valid() {
        Err(AttachmentValidationError::Invalid)
    } else if attachment.is_oversized() {
        Err(AttachmentValidationError::TooLarge)
    } else {
        Ok(())
    }
}

/// One stored media attachment metadata item.
///
/// Images, PDF documents, and voice messages are supported without changing
/// the schema v9 `attachment_json` column shape. The manual [`fmt::Debug`]
/// implementation delegates to the redacted item formatting.
#[derive(Clone, PartialEq, Eq)]
pub enum MediaAttachment {
    /// A supported image item.
    Image(ImageAttachment),
    /// A supported single PDF document item.
    Pdf(PdfAttachment),
    /// A supported single voice message item.
    Voice(VoiceAttachment),
}

/// Backwards-friendly alias for one media attachment metadata item.
pub type Attachment = MediaAttachment;

impl MediaAttachment {
    /// Builds an image metadata item.
    pub fn image(attachment: ImageAttachment) -> Self {
        Self::Image(attachment)
    }

    /// Builds a PDF metadata item.
    pub fn pdf(attachment: PdfAttachment) -> Self {
        Self::Pdf(attachment)
    }

    /// Builds a voice metadata item.
    pub fn voice(attachment: VoiceAttachment) -> Self {
        Self::Voice(attachment)
    }

    /// Returns the image metadata when this item is an image.
    ///
    /// # Panics
    ///
    /// Panics when this item is not an image. Use [`Self::as_image_opt`] when
    /// the item kind is not known in advance.
    pub fn as_image(&self) -> &ImageAttachment {
        match self {
            Self::Image(attachment) => attachment,
            Self::Pdf(_) | Self::Voice(_) => {
                panic!("media attachment is not an image")
            }
        }
    }

    /// Returns the image metadata when this item is an image.
    pub fn as_image_opt(&self) -> Option<&ImageAttachment> {
        match self {
            Self::Image(attachment) => Some(attachment),
            Self::Pdf(_) | Self::Voice(_) => None,
        }
    }

    /// Returns the PDF metadata when this item is a PDF document.
    pub fn as_pdf(&self) -> Option<&PdfAttachment> {
        match self {
            Self::Pdf(attachment) => Some(attachment),
            Self::Image(_) | Self::Voice(_) => None,
        }
    }

    /// Returns the voice metadata when this item is a voice message.
    pub fn as_voice(&self) -> Option<&VoiceAttachment> {
        match self {
            Self::Voice(attachment) => Some(attachment),
            Self::Image(_) | Self::Pdf(_) => None,
        }
    }

    /// Consumes the item and returns the image metadata.
    ///
    /// # Panics
    ///
    /// Panics when this item is not an image.
    pub fn into_image(self) -> ImageAttachment {
        match self {
            Self::Image(attachment) => attachment,
            Self::Pdf(_) | Self::Voice(_) => {
                panic!("media attachment is not an image")
            }
        }
    }

    /// Returns whether this item's metadata satisfies all bounds.
    pub fn is_valid(&self) -> bool {
        match self {
            Self::Image(attachment) => attachment.is_valid(),
            Self::Pdf(attachment) => attachment.is_valid(),
            Self::Voice(attachment) => attachment.is_valid(),
        }
    }

    /// Returns whether Telegram metadata already reports an oversized item.
    pub fn is_oversized(&self) -> bool {
        match self {
            Self::Image(attachment) => attachment.is_oversized(),
            Self::Pdf(attachment) => attachment.is_oversized(),
            Self::Voice(attachment) => attachment.is_oversized(),
        }
    }

    /// Safe human-readable metadata summary without identifiers or filenames.
    pub fn metadata_summary(&self) -> String {
        match self {
            Self::Image(attachment) => attachment.metadata_summary(),
            Self::Pdf(attachment) => attachment.metadata_summary(),
            Self::Voice(attachment) => attachment.metadata_summary(),
        }
    }

    /// Static attachment kind used in safe metadata JSON and logs.
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::Image(_) => "image",
            Self::Pdf(_) => "pdf",
            Self::Voice(_) => "voice",
        }
    }
}

impl fmt::Debug for MediaAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Image(attachment) => f.debug_tuple("Image").field(attachment).finish(),
            Self::Pdf(attachment) => f.debug_tuple("Pdf").field(attachment).finish(),
            Self::Voice(attachment) => f.debug_tuple("Voice").field(attachment).finish(),
        }
    }
}

/// Validates one non-album media attachment metadata item.
pub fn validate_attachment(attachment: &MediaAttachment) -> Result<(), AttachmentValidationError> {
    if !attachment.is_valid() {
        Err(AttachmentValidationError::Invalid)
    } else if attachment.is_oversized() {
        Err(AttachmentValidationError::TooLarge)
    } else {
        Ok(())
    }
}

/// Reason an image album cannot be validated for dispatch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AlbumValidationError {
    /// The list is empty or exceeds [`MAX_ALBUM_IMAGES`].
    InvalidCount,
    /// An item has invalid or missing metadata.
    InvalidItem,
    /// An item or the reported total exceeds the size limits.
    TooLarge,
}

/// Validates a non-empty bounded image album metadata list for dispatch.
///
/// Enforces 1..=[`MAX_ALBUM_IMAGES`], per-item metadata validity, the 10 MiB
/// per-image decoded limit, and the 30 MiB total decoded limit using reported
/// sizes where available. Unknown sizes are checked again against downloaded
/// byte counts at dispatch.
pub fn validate_album_images(images: &[ImageAttachment]) -> Result<(), AlbumValidationError> {
    if images.is_empty() || images.len() > MAX_ALBUM_IMAGES {
        return Err(AlbumValidationError::InvalidCount);
    }
    let mut known_total: u64 = 0;
    let mut unknown_seen = false;
    for image in images {
        if !image.is_valid() {
            return Err(AlbumValidationError::InvalidItem);
        }
        if image.is_oversized() {
            return Err(AlbumValidationError::TooLarge);
        }
        match image.file_size {
            Some(size) => {
                known_total = known_total.saturating_add(size);
                if known_total > MAX_ALBUM_BYTES {
                    return Err(AlbumValidationError::TooLarge);
                }
            }
            None => unknown_seen = true,
        }
    }
    if !unknown_seen && known_total > MAX_ALBUM_BYTES {
        return Err(AlbumValidationError::TooLarge);
    }
    Ok(())
}

/// Attachment state carried by an admitted Telegram message.
///
/// `Unsupported` is a typed marker for non-image/non-PDF/non-voice documents,
/// stickers, video, audio, animations, voice/PDF items inside media groups, and
/// missing or invalid attachment metadata. It carries no content and lets the
/// dialogue send a polite static refusal after admission without downloading
/// anything.
#[derive(Clone, PartialEq, Eq)]
pub enum MessageAttachment {
    /// A supported single image attachment with validated metadata.
    Image(ImageAttachment),
    /// A supported single PDF document attachment with validated metadata.
    Pdf(PdfAttachment),
    /// A supported single voice message with validated metadata.
    Voice(VoiceAttachment),
    /// A supported image album in deterministic order.
    ///
    /// Callers must enforce [`MAX_ALBUM_IMAGES`]; the daemon constructs an
    /// over-limit marker with extra items only so the dialogue can return the
    /// static album-limit refusal without downloading.
    Album(Vec<ImageAttachment>),
    /// A message carrying unsupported or malformed media metadata.
    Unsupported,
}

impl MessageAttachment {
    /// Returns the supported image metadata list for an image or album.
    ///
    /// Returns `None` for [`Self::Pdf`], [`Self::Voice`], and
    /// [`Self::Unsupported`].
    pub fn images(&self) -> Option<&[ImageAttachment]> {
        match self {
            Self::Image(attachment) => Some(std::slice::from_ref(attachment)),
            Self::Album(attachments) => Some(attachments),
            Self::Pdf(_) | Self::Voice(_) | Self::Unsupported => None,
        }
    }

    /// Returns the supported single PDF document metadata, when present.
    pub fn pdf(&self) -> Option<&PdfAttachment> {
        match self {
            Self::Pdf(attachment) => Some(attachment),
            _ => None,
        }
    }

    /// Alias for [`Self::pdf`] matching the `AcceptedUpdate` accessor name.
    pub fn pdf_attachment(&self) -> Option<&PdfAttachment> {
        self.pdf()
    }

    /// Returns the supported single voice message metadata, when present.
    pub fn voice(&self) -> Option<&VoiceAttachment> {
        match self {
            Self::Voice(attachment) => Some(attachment),
            _ => None,
        }
    }

    /// Alias for [`Self::voice`] matching the `AcceptedUpdate` accessor name.
    pub fn voice_attachment(&self) -> Option<&VoiceAttachment> {
        self.voice()
    }

    /// Returns whether this marker is unsupported media.
    pub fn is_unsupported(&self) -> bool {
        matches!(self, Self::Unsupported)
    }
}

impl fmt::Debug for MessageAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Image(attachment) => f.debug_tuple("Image").field(attachment).finish(),
            Self::Pdf(attachment) => f.debug_tuple("Pdf").field(attachment).finish(),
            Self::Voice(attachment) => f.debug_tuple("Voice").field(attachment).finish(),
            Self::Album(attachments) => f.debug_tuple("Album").field(attachments).finish(),
            Self::Unsupported => f.write_str("Unsupported"),
        }
    }
}

/// Validates a Telegram `file_id`: non-empty printable ASCII without spaces,
/// bounded by [`MAX_ATTACHMENT_FILE_ID_BYTES`].
pub fn is_valid_telegram_file_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ATTACHMENT_FILE_ID_BYTES
        && value.bytes().all(|byte| (0x21..=0x7E).contains(&byte))
}

/// Validates an already-sanitized attachment filename.
pub fn is_safe_attachment_file_name(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_ATTACHMENT_FILE_NAME_BYTES
        && value.trim() == value
        && value != "."
        && value != ".."
        && !value.contains('/')
        && !value.contains('\\')
        && !value.chars().any(char::is_control)
}

/// Returns whether `value` contains an inline payload or data-URL marker that
/// must never be accepted as attachment metadata.
pub fn contains_inline_payload_marker(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    lower.starts_with("data:")
        || lower.contains(";base64")
        || lower.contains("base64,")
        || lower.contains("base64")
}

/// Validates a Telegram `media_group_id`: 1..=[`MAX_MEDIA_GROUP_ID_BYTES`]
/// ASCII alphanumeric, `_`, or `-` bytes.
pub fn is_valid_media_group_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= MAX_MEDIA_GROUP_ID_BYTES
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

/// Sanitizes an untrusted optional Telegram filename.
///
/// Trims surrounding whitespace and strips any directory prefix (both `/` and
/// `\`), then rejects empty, dot-only, control-containing, or overlong names
/// by returning `None`. The result is metadata only and is never used as a
/// filesystem path.
pub fn sanitize_attachment_file_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = trimmed.rsplit(['/', '\\']).next().unwrap_or(trimmed);
    if !is_safe_attachment_file_name(base) || contains_inline_payload_marker(base) {
        return None;
    }
    Some(base.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

    fn image(file_id: &str, file_size: Option<u64>) -> ImageAttachment {
        ImageAttachment {
            file_id: file_id.to_owned(),
            mime: ImageMime::Png,
            file_size,
            file_name: Some("private-screenshot.png".to_owned()),
        }
    }

    #[test]
    fn mime_parse_accepts_only_the_three_allowed_types() {
        assert_eq!(ImageMime::parse("image/jpeg"), Some(ImageMime::Jpeg));
        assert_eq!(ImageMime::parse("IMAGE/PNG"), Some(ImageMime::Png));
        assert_eq!(ImageMime::parse(" image/webp "), Some(ImageMime::WebP));
        assert_eq!(ImageMime::parse("image/gif"), None);
        assert_eq!(ImageMime::parse("application/pdf"), None);
        assert_eq!(ImageMime::parse(""), None);
    }

    #[test]
    fn magic_detection_covers_jpeg_png_webp_and_rejects_unknown_or_truncated() {
        assert_eq!(
            ImageMime::from_magic(&[0xFF, 0xD8, 0xFF, 0xE0]),
            Some(ImageMime::Jpeg)
        );
        assert_eq!(ImageMime::from_magic(&PNG_SIGNATURE), Some(ImageMime::Png));
        assert_eq!(
            ImageMime::from_magic(b"RIFF\x00\x00\x00\x00WEBP"),
            Some(ImageMime::WebP)
        );
        assert_eq!(ImageMime::from_magic(&[0xFF, 0xD8]), None);
        assert_eq!(ImageMime::from_magic(&PNG_SIGNATURE[..7]), None);
        assert_eq!(ImageMime::from_magic(b"RIFF\x00\x00\x00\x00WAVE"), None);
        assert_eq!(ImageMime::from_magic(b"GIF89a"), None);
        assert_eq!(ImageMime::from_magic(b""), None);
    }

    #[test]
    fn magic_does_not_accept_mismatched_mime() {
        assert!(ImageMime::Jpeg.matches_magic(&[0xFF, 0xD8, 0xFF]));
        assert!(!ImageMime::Jpeg.matches_magic(&PNG_SIGNATURE));
        assert!(ImageMime::Png.matches_magic(&PNG_SIGNATURE));
        assert!(!ImageMime::WebP.matches_magic(b"RIFF1234WAVE"));
        assert!(ImageMime::WebP.matches_magic(b"RIFF1234WEBP"));
    }

    #[test]
    fn file_id_validation_bounds_and_rejects_control_or_whitespace() {
        assert!(is_valid_telegram_file_id("AgACAgIAAxkBAA-test_file.id"));
        assert!(!is_valid_telegram_file_id(""));
        assert!(!is_valid_telegram_file_id("with space"));
        assert!(!is_valid_telegram_file_id("line\nbreak"));
        assert!(!is_valid_telegram_file_id("nul\0byte"));
        assert!(!is_valid_telegram_file_id(
            &"a".repeat(MAX_ATTACHMENT_FILE_ID_BYTES + 1)
        ));
        assert!(is_valid_telegram_file_id(
            &"a".repeat(MAX_ATTACHMENT_FILE_ID_BYTES)
        ));
    }

    #[test]
    fn invalid_payload_markers_are_rejected_in_metadata() {
        let mut attachment = image("data:image/png;base64,AAAA", Some(10));
        assert!(!attachment.is_valid());
        attachment.file_id = "valid-file-id".to_owned();
        attachment.file_name = Some("data:image/png;base64,AAAA".to_owned());
        assert!(!attachment.is_valid());
        assert_eq!(
            sanitize_attachment_file_name("base64-encoded-name.png"),
            None
        );
    }

    #[test]
    fn filename_sanitization_strips_paths_and_rejects_unsafe_names() {
        assert_eq!(
            sanitize_attachment_file_name("  photo.png  ").as_deref(),
            Some("photo.png")
        );
        assert_eq!(
            sanitize_attachment_file_name("../../etc/passwd").as_deref(),
            Some("passwd")
        );
        assert_eq!(
            sanitize_attachment_file_name("C:\\temp\\image.jpg").as_deref(),
            Some("image.jpg")
        );
        assert_eq!(sanitize_attachment_file_name(".."), None);
        assert_eq!(sanitize_attachment_file_name("/path/.."), None);
        assert_eq!(sanitize_attachment_file_name("bad\nname.png"), None);
        assert_eq!(sanitize_attachment_file_name("   "), None);
        assert_eq!(
            sanitize_attachment_file_name(&format!(
                "{}.png",
                "a".repeat(MAX_ATTACHMENT_FILE_NAME_BYTES)
            )),
            None
        );
    }

    #[test]
    fn media_group_id_validation_is_bounded_and_ascii_safe() {
        assert!(is_valid_media_group_id("AgAA-test_group123"));
        assert!(is_valid_media_group_id(
            &"a".repeat(MAX_MEDIA_GROUP_ID_BYTES)
        ));
        for bad in [
            "",
            "with space",
            "slash/path",
            "dot.group",
            "colon:group",
            "line\nbreak",
            &"a".repeat(MAX_MEDIA_GROUP_ID_BYTES + 1),
        ] {
            assert!(!is_valid_media_group_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn attachment_metadata_validation_and_debug_redaction() {
        let attachment = ImageAttachment {
            file_id: "secret-file-id-value".to_owned(),
            mime: ImageMime::Png,
            file_size: Some(1234),
            file_name: Some("private-screenshot.png".to_owned()),
        };
        assert!(attachment.is_valid());
        assert!(!attachment.is_oversized());
        let debug = format!("{attachment:?}");
        assert!(!debug.contains("secret-file-id-value"), "{debug}");
        assert!(!debug.contains("private-screenshot.png"), "{debug}");
        assert!(debug.contains("[REDACTED]"), "{debug}");
        assert!(debug.contains("Png"), "{debug}");
        assert!(debug.contains("1234"), "{debug}");

        let wrapped = MessageAttachment::Image(attachment.clone());
        let debug = format!("{wrapped:?}");
        assert!(!debug.contains("secret-file-id-value"));
        assert!(!debug.contains("private-screenshot.png"));
        assert_eq!(
            format!("{:?}", MessageAttachment::Unsupported),
            "Unsupported"
        );

        let album = MessageAttachment::Album(vec![attachment.clone(), attachment]);
        let debug = format!("{album:?}");
        assert!(!debug.contains("secret-file-id-value"), "{debug}");
        assert!(!debug.contains("private-screenshot.png"), "{debug}");
        assert!(debug.contains("Album"), "{debug}");

        let media = MediaAttachment::image(ImageAttachment {
            file_id: "secret-media-id".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: None,
            file_name: Some("secret-media-name.jpg".to_owned()),
        });
        let debug = format!("{media:?}");
        assert!(!debug.contains("secret-media-id"), "{debug}");
        assert!(!debug.contains("secret-media-name.jpg"), "{debug}");
        assert_eq!(media.metadata_summary(), "image/jpeg (size unknown)");
        assert_eq!(
            media.as_image().file_name.as_deref(),
            Some("secret-media-name.jpg")
        );
    }

    #[test]
    fn oversized_metadata_is_valid_but_flagged_and_absurd_sizes_rejected() {
        let oversized = ImageAttachment {
            file_id: "file-id".to_owned(),
            mime: ImageMime::Jpeg,
            file_size: Some(MAX_IMAGE_ATTACHMENT_BYTES + 1),
            file_name: None,
        };
        assert!(oversized.is_valid());
        assert!(oversized.is_oversized());
        assert_eq!(
            oversized.metadata_summary(),
            format!("image/jpeg ({} bytes)", MAX_IMAGE_ATTACHMENT_BYTES + 1)
        );

        for bad_size in [0, MAX_IMAGE_REPORTED_FILE_SIZE + 1] {
            let bad = ImageAttachment {
                file_size: Some(bad_size),
                ..oversized.clone()
            };
            assert!(!bad.is_valid(), "size {bad_size} must be invalid");
        }
        let unknown = ImageAttachment {
            file_size: None,
            ..oversized
        };
        assert!(unknown.is_valid());
        assert!(!unknown.is_oversized());
        assert_eq!(unknown.metadata_summary(), "image/jpeg (size unknown)");
    }

    fn pdf(file_id: &str, file_size: Option<u64>) -> PdfAttachment {
        PdfAttachment {
            file_id: file_id.to_owned(),
            file_size,
            file_name: Some("private-report.pdf".to_owned()),
        }
    }

    #[test]
    fn pdf_magic_validation_accepts_only_pdf_prefix() {
        assert!(has_pdf_magic(b"%PDF-1.7\n"));
        assert!(has_pdf_magic(b"%PDF-"));
        assert!(PdfAttachment::matches_magic(b"%PDF-1.4\nbody"));
        assert!(!has_pdf_magic(b""));
        assert!(!has_pdf_magic(b"%PDF"));
        assert!(!has_pdf_magic(b" %PDF-1.4"));
        assert!(!has_pdf_magic(b"%PDX-1.4"));
        assert!(!has_pdf_magic(b"\xFF\xD8\xFF"));
    }

    #[test]
    fn pdf_metadata_validation_bounds_magic_and_debug_redaction() {
        let valid = pdf("pdf-secret-file-id", Some(2048));
        assert!(valid.is_valid());
        assert!(!valid.is_oversized());
        assert_eq!(valid.mime(), PDF_MIME);
        assert_eq!(valid.metadata_summary(), "application/pdf (2048 bytes)");
        assert_eq!(validate_pdf_attachment(&valid), Ok(()));
        let debug = format!("{valid:?}");
        assert!(!debug.contains("pdf-secret-file-id"), "{debug}");
        assert!(!debug.contains("private-report.pdf"), "{debug}");
        assert!(debug.contains("[REDACTED]"), "{debug}");

        let oversized = pdf("file-id", Some(MAX_PDF_ATTACHMENT_BYTES + 1));
        assert!(oversized.is_valid());
        assert!(oversized.is_oversized());
        assert_eq!(
            validate_pdf_attachment(&oversized),
            Err(AttachmentValidationError::TooLarge)
        );
        let unknown = PdfAttachment {
            file_size: None,
            ..valid.clone()
        };
        assert!(unknown.is_valid());
        assert!(!unknown.is_oversized());
        assert_eq!(unknown.metadata_summary(), "application/pdf (size unknown)");

        for bad_size in [0, MAX_PDF_REPORTED_FILE_SIZE + 1] {
            let bad = PdfAttachment {
                file_size: Some(bad_size),
                ..valid.clone()
            };
            assert!(!bad.is_valid(), "size {bad_size}");
            assert_eq!(
                validate_pdf_attachment(&bad),
                Err(AttachmentValidationError::Invalid)
            );
        }
        let mut bad_id = valid.clone();
        bad_id.file_id = "data:application/pdf;base64,AAAA".to_owned();
        assert!(!bad_id.is_valid());
        let mut bad_name = valid;
        bad_name.file_name = Some("base64-payload.pdf".to_owned());
        assert!(!bad_name.is_valid());

        let media = MediaAttachment::pdf(pdf("media-pdf-secret", Some(10)));
        assert!(media.is_valid());
        assert_eq!(media.kind(), "pdf");
        assert!(media.as_image_opt().is_none());
        assert_eq!(
            media.as_pdf().expect("pdf metadata").file_id,
            "media-pdf-secret"
        );
        assert_eq!(validate_attachment(&media), Ok(()));
        let debug = format!("{media:?}");
        assert!(!debug.contains("media-pdf-secret"), "{debug}");
        assert!(!debug.contains("private-report.pdf"), "{debug}");
        assert_eq!(media.metadata_summary(), "application/pdf (10 bytes)");

        let message = MessageAttachment::Pdf(pdf("message-pdf-secret", None));
        assert_eq!(message.images(), None);
        assert_eq!(
            message.pdf().expect("pdf attachment").file_id,
            "message-pdf-secret"
        );
        assert!(!message.is_unsupported());
        let debug = format!("{message:?}");
        assert!(!debug.contains("message-pdf-secret"), "{debug}");
        assert!(!debug.contains("private-report.pdf"), "{debug}");
        assert_eq!(
            validate_attachment(&MediaAttachment::Pdf(PdfAttachment {
                file_id: "bad id".to_owned(),
                file_size: None,
                file_name: None,
            })),
            Err(AttachmentValidationError::Invalid)
        );
        assert_eq!(
            validate_attachment(&MediaAttachment::Pdf(pdf(
                "valid",
                Some(MAX_PDF_ATTACHMENT_BYTES + 1)
            ))),
            Err(AttachmentValidationError::TooLarge)
        );
    }

    #[test]
    fn album_limits_and_validation() {
        let ten = vec![image("file-id", Some(1024)); MAX_ALBUM_IMAGES];
        assert_eq!(validate_album_images(&ten), Ok(()));
        assert_eq!(
            validate_album_images(&[]),
            Err(AlbumValidationError::InvalidCount)
        );
        let eleven = vec![image("file-id", Some(1024)); MAX_ALBUM_IMAGES + 1];
        assert_eq!(
            validate_album_images(&eleven),
            Err(AlbumValidationError::InvalidCount)
        );
        let too_large_item = vec![image("file-id", Some(MAX_IMAGE_ATTACHMENT_BYTES + 1))];
        assert_eq!(
            validate_album_images(&too_large_item),
            Err(AlbumValidationError::TooLarge)
        );
        let four_large = vec![image("file-id", Some(9 * 1024 * 1024)); 4];
        assert_eq!(
            validate_album_images(&four_large),
            Err(AlbumValidationError::TooLarge)
        );
        let mut invalid = vec![image("bad id", Some(1024))];
        assert_eq!(
            validate_album_images(&invalid),
            Err(AlbumValidationError::InvalidItem)
        );
        invalid[0].file_id = "valid".to_owned();
        assert_eq!(validate_album_images(&invalid), Ok(()));
        assert_eq!(MAX_ALBUM_BYTES, 30 * 1024 * 1024);
    }

    fn voice(file_id: &str, duration_secs: u32, file_size: Option<u64>) -> VoiceAttachment {
        VoiceAttachment {
            file_id: file_id.to_owned(),
            file_size,
            duration_secs,
        }
    }

    fn ogg_opus_bytes() -> Vec<u8> {
        let mut bytes = b"OggS".to_vec();
        bytes.extend_from_slice(&[0u8; 24]);
        bytes.extend_from_slice(b"OpusHead");
        bytes.extend_from_slice(&[0u8; 16]);
        bytes
    }

    #[test]
    fn voice_magic_accepts_ogg_opus_and_rejects_mismatches() {
        let valid = ogg_opus_bytes();
        assert!(has_ogg_opus_magic(&valid));
        assert!(VoiceAttachment::matches_magic(&valid));
        assert!(!has_ogg_opus_magic(b""));
        assert!(!has_ogg_opus_magic(b"OggS"));
        assert!(!has_ogg_opus_magic(b"OggS0123456789012345678901"));
        assert!(!has_ogg_opus_magic(
            b"NotOggS-0123456789012345678901OpusHead"
        ));
        assert!(!has_ogg_opus_magic(b"OggSOpusHea"));
        // OpusHead must fit completely within the first 64 bytes.
        let mut boundary = b"OggS".to_vec();
        boundary.resize(57, b'x');
        boundary.extend_from_slice(b"OpusHead");
        assert!(!has_ogg_opus_magic(&boundary));
        let mut fits = b"OggS".to_vec();
        fits.resize(56, b'x');
        fits.extend_from_slice(b"OpusHead");
        assert!(has_ogg_opus_magic(&fits));
    }

    #[test]
    fn voice_metadata_validation_bounds_duration_size_and_redacts_debug() {
        let valid = voice("voice-secret-file-id", 12, Some(2048));
        assert!(valid.is_valid());
        assert!(!valid.is_oversized());
        assert_eq!(valid.mime(), VOICE_MIME);
        assert_eq!(valid.metadata_summary(), "audio/ogg, 12s (2048 bytes)");
        assert_eq!(validate_voice_attachment(&valid), Ok(()));
        let debug = format!("{valid:?}");
        assert!(!debug.contains("voice-secret-file-id"), "{debug}");
        assert!(debug.contains("[REDACTED]"), "{debug}");
        assert!(debug.contains("audio/ogg"), "{debug}");
        assert!(debug.contains("12"), "{debug}");

        let unknown = voice("file-id", 1, None);
        assert!(unknown.is_valid());
        assert_eq!(unknown.metadata_summary(), "audio/ogg, 1s (size unknown)");
        let max_duration = voice("file-id", MAX_VOICE_DURATION_SECS, None);
        assert!(max_duration.is_valid());
        assert!(validate_voice_attachment(&max_duration).is_ok());

        for duration in [0, MAX_VOICE_DURATION_SECS + 1, u32::MAX] {
            let bad = voice("file-id", duration, None);
            assert!(!bad.is_valid(), "duration {duration}");
            assert_eq!(
                validate_voice_attachment(&bad),
                Err(AttachmentValidationError::Invalid)
            );
        }
        for size in [0, MAX_VOICE_REPORTED_FILE_SIZE + 1] {
            let bad = voice("file-id", 10, Some(size));
            assert!(!bad.is_valid(), "size {size}");
            assert_eq!(
                validate_voice_attachment(&bad),
                Err(AttachmentValidationError::Invalid)
            );
        }
        let oversized = voice("file-id", 10, Some(MAX_VOICE_ATTACHMENT_BYTES + 1));
        assert!(oversized.is_valid());
        assert!(oversized.is_oversized());
        assert_eq!(
            validate_voice_attachment(&oversized),
            Err(AttachmentValidationError::TooLarge)
        );

        let mut bad_id = valid.clone();
        bad_id.file_id = "data:audio/ogg;base64,AAAA".to_owned();
        assert!(!bad_id.is_valid());
        let mut bad_space = valid.clone();
        bad_space.file_id = "bad id".to_owned();
        assert!(!bad_space.is_valid());

        let media = MediaAttachment::voice(voice("media-voice-secret", 30, Some(4096)));
        assert!(media.is_valid());
        assert_eq!(media.kind(), "voice");
        assert!(media.as_image_opt().is_none());
        assert!(media.as_pdf().is_none());
        assert_eq!(
            media.as_voice().expect("voice metadata").file_id,
            "media-voice-secret"
        );
        assert_eq!(validate_attachment(&media), Ok(()));
        let debug = format!("{media:?}");
        assert!(!debug.contains("media-voice-secret"), "{debug}");
        assert_eq!(media.metadata_summary(), "audio/ogg, 30s (4096 bytes)");

        let message = MessageAttachment::Voice(voice("message-voice-secret", 5, None));
        assert_eq!(message.images(), None);
        assert_eq!(
            message.voice().expect("voice attachment").file_id,
            "message-voice-secret"
        );
        assert_eq!(
            message
                .voice_attachment()
                .expect("voice attachment alias")
                .duration_secs,
            5
        );
        assert!(!message.is_unsupported());
        let debug = format!("{message:?}");
        assert!(!debug.contains("message-voice-secret"), "{debug}");
        assert_eq!(
            validate_attachment(&MediaAttachment::Voice(voice(
                "valid",
                MAX_VOICE_DURATION_SECS + 1,
                None
            ))),
            Err(AttachmentValidationError::Invalid)
        );
        assert_eq!(
            validate_attachment(&MediaAttachment::Voice(voice(
                "valid",
                10,
                Some(MAX_VOICE_ATTACHMENT_BYTES + 1)
            ))),
            Err(AttachmentValidationError::TooLarge)
        );
        assert_eq!(VOICE_MIME, "audio/ogg");
        assert_eq!(MAX_VOICE_ATTACHMENT_BYTES, 10 * 1024 * 1024);
        assert_eq!(MAX_TRANSCRIPT_CHARS, 20_000);
    }
}
