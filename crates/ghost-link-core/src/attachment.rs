//! Pure attachment metadata types and validation helpers.
//!
//! Incoming Telegram image attachments are represented by safe, bounded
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
            && self
                .file_size
                .is_none_or(|size| size > 0 && size <= MAX_IMAGE_REPORTED_FILE_SIZE)
            && self
                .file_name
                .as_deref()
                .is_none_or(is_safe_attachment_file_name)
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

/// Attachment state carried by an admitted Telegram message.
///
/// `Unsupported` is a typed marker for non-image documents, stickers, video,
/// voice, audio, animations, and missing or invalid attachment metadata. It
/// carries no content and lets the dialogue send a polite static refusal after
/// admission without downloading anything.
#[derive(Clone, PartialEq, Eq)]
pub enum MessageAttachment {
    /// A supported single image attachment with validated metadata.
    Image(ImageAttachment),
    /// A message carrying unsupported or malformed media metadata.
    Unsupported,
}

impl fmt::Debug for MessageAttachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Image(attachment) => f.debug_tuple("Image").field(attachment).finish(),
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
    if !is_safe_attachment_file_name(base) {
        return None;
    }
    Some(base.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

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

        let wrapped = MessageAttachment::Image(attachment);
        let debug = format!("{wrapped:?}");
        assert!(!debug.contains("secret-file-id-value"));
        assert!(!debug.contains("private-screenshot.png"));
        assert_eq!(
            format!("{:?}", MessageAttachment::Unsupported),
            "Unsupported"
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
}
