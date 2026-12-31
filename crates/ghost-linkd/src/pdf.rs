//! Bounded local PDF text extraction using `pdftotext`.
//!
//! Validated PDF bytes are written to a unique service-private temporary file
//! (mode `0600`) that is removed on every success, failure, or panic path. The
//! subprocess is launched with a fixed binary and fixed argument vector, no
//! shell, a cleared environment containing only a minimal `PATH`, null stdin
//! and stderr, a 10 second timeout with kill+reap, and a bounded stdout read.
//! The fixed argv probes at most [`PDF_PAGE_PROBE_PAGES`] (101) pages, splits
//! page chunks on form-feed separators, keeps only the first
//! [`MAX_PDF_PAGES`] (100) pages, and marks truncation when an extra page was
//! detected. Output is sanitized, trimmed, capped at
//! [`ghost_link_core::MAX_PDF_TEXT_CHARS`] characters on a UTF-8 boundary, and
//! annotated once with a fixed truncation marker when any output/page/character
//! cap is reached. Errors are static and never include PDF text or raw errors.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use ghost_link_core::{
    MAX_PDF_ATTACHMENT_BYTES, MAX_PDF_PAGES, MAX_PDF_TEXT_CHARS, PDF_EXTRACT_TIMEOUT_SECS,
    has_pdf_magic,
};
use uuid::Uuid;

/// Fixed executable name used for local PDF text extraction.
pub const PDFTOTEXT_PROGRAM: &str = "pdftotext";
/// Minimal `PATH` exposed to the extractor subprocess.
pub const PDFTOTEXT_MINIMAL_PATH: &str = "/usr/bin:/bin";
/// Marker appended when extracted text is truncated by a page, character, or output cap.
pub const PDF_TRUNCATION_MARKER: &str = "[... PDF text truncated ...]";
/// Upper page bound passed to `pdftotext` as a bounded page probe (100 kept + 1 probe page).
pub const PDF_PAGE_PROBE_PAGES: usize = MAX_PDF_PAGES + 1;
/// Raw stdout read cap before the child is terminated and output truncated.
pub const PDF_STDOUT_READ_CAP_BYTES: usize = 1024 * 1024;
const PDF_FORM_FEED: u8 = 0x0C;
const CHILD_POLL_INTERVAL: Duration = Duration::from_millis(5);

/// Bounded extracted PDF text ready for one transient prompt.
///
/// The manual [`fmt::Debug`] implementation redacts `text` so extracted PDF
/// content cannot leak through formatting.
#[derive(Clone, PartialEq, Eq)]
pub struct PdfExtraction {
    /// Sanitized extracted text (with a fixed truncation marker when truncated).
    pub text: String,
    /// Number of extracted content characters (bounded by `MAX_PDF_TEXT_CHARS`).
    pub chars: usize,
    /// Whether a page/output/character cap was reached.
    pub truncated: bool,
}

impl fmt::Debug for PdfExtraction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PdfExtraction")
            .field("text", &"[REDACTED]")
            .field("chars", &self.chars)
            .field("truncated", &self.truncated)
            .finish()
    }
}

/// Static PDF extraction failure classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfExtractError {
    /// The PDF bytes are empty, invalid, or exceed the attachment limit.
    InvalidInput,
    /// The `pdftotext` binary could not be found.
    MissingBinary,
    /// Spawning, waiting for, or reading from the child failed.
    Io,
    /// Creating or writing the private temporary PDF file failed.
    TempFile,
    /// Extraction exceeded the bounded timeout and was killed/reaped.
    Timeout,
    /// Extraction exited with a non-zero status.
    NonZeroExit,
    /// Extraction produced no non-whitespace text.
    EmptyOutput,
}

impl PdfExtractError {
    /// Static safe error kind used for logs.
    pub const fn kind(self) -> &'static str {
        match self {
            Self::InvalidInput => "invalid_input",
            Self::MissingBinary => "missing_binary",
            Self::Io => "io",
            Self::TempFile => "temp_file",
            Self::Timeout => "timeout",
            Self::NonZeroExit => "non_zero_exit",
            Self::EmptyOutput => "empty_output",
        }
    }
}

/// Injectable bounded PDF text extractor.
pub trait PdfExtractor: Send + Sync {
    /// Extracts bounded text from one validated PDF payload.
    fn extract(&self, pdf_bytes: &[u8]) -> Result<PdfExtraction, PdfExtractError>;
}

/// Local `pdftotext`-backed extractor used in production.
pub struct LocalPdfExtractor {
    program: OsString,
    temp_directory: Option<PathBuf>,
    timeout: Duration,
}

impl Default for LocalPdfExtractor {
    fn default() -> Self {
        Self {
            program: OsString::from(PDFTOTEXT_PROGRAM),
            temp_directory: None,
            timeout: Duration::from_secs(PDF_EXTRACT_TIMEOUT_SECS),
        }
    }
}

impl LocalPdfExtractor {
    /// Creates a local extractor with the fixed binary and production bounds.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates an extractor with an overridden program/temp dir/timeout for tests.
    #[cfg(test)]
    pub(crate) fn with_program_for_test(
        program: impl Into<OsString>,
        temp_directory: PathBuf,
        timeout: Duration,
    ) -> Self {
        Self {
            program: program.into(),
            temp_directory: Some(temp_directory),
            timeout,
        }
    }

    fn temp_directory(&self) -> PathBuf {
        self.temp_directory
            .clone()
            .unwrap_or_else(std::env::temp_dir)
    }
}

impl PdfExtractor for LocalPdfExtractor {
    fn extract(&self, pdf_bytes: &[u8]) -> Result<PdfExtraction, PdfExtractError> {
        if pdf_bytes.is_empty()
            || !has_pdf_magic(pdf_bytes)
            || u64::try_from(pdf_bytes.len()).unwrap_or(u64::MAX) > MAX_PDF_ATTACHMENT_BYTES
        {
            return Err(PdfExtractError::InvalidInput);
        }
        let temp = TempPdfFile::create(pdf_bytes, &self.temp_directory())?;
        let command = pdftotext_command(&self.program, temp.path());
        extract_with_command(command, self.timeout)
    }
}

/// Builds the fixed-argv, no-shell `pdftotext` command for one temp file.
pub(crate) fn pdftotext_command(program: &OsStr, pdf_path: &Path) -> Command {
    let mut command = Command::new(program);
    command
        .arg("-q")
        .arg("-enc")
        .arg("UTF-8")
        .arg("-f")
        .arg("1")
        .arg("-l")
        .arg(PDF_PAGE_PROBE_PAGES.to_string())
        .arg(pdf_path)
        .arg("-")
        .env_clear()
        .env("PATH", PDFTOTEXT_MINIMAL_PATH)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    command
}

struct TempPdfFile {
    path: PathBuf,
}

impl TempPdfFile {
    fn create(bytes: &[u8], temp_directory: &Path) -> Result<Self, PdfExtractError> {
        let path = temp_directory.join(format!(".ghostlink-pdf-{}.pdf", Uuid::new_v4().simple()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&path).map_err(|_| PdfExtractError::TempFile)?;
        let guard = Self { path };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&guard.path, fs::Permissions::from_mode(0o600))
                .map_err(|_| PdfExtractError::TempFile)?;
        }
        file.write_all(bytes)
            .map_err(|_| PdfExtractError::TempFile)?;
        file.flush().map_err(|_| PdfExtractError::TempFile)?;
        Ok(guard)
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempPdfFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

enum WaitOutcome {
    Exited(ExitStatus),
    OutputCap,
    Timeout,
    WaitError,
}

fn extract_with_command(
    mut command: Command,
    timeout: Duration,
) -> Result<PdfExtraction, PdfExtractError> {
    let mut child = command.spawn().map_err(|error| match error.kind() {
        std::io::ErrorKind::NotFound => PdfExtractError::MissingBinary,
        _ => PdfExtractError::Io,
    })?;
    let Some(stdout) = child.stdout.take() else {
        kill_and_reap(&mut child);
        return Err(PdfExtractError::Io);
    };

    let overflow = Arc::new(AtomicBool::new(false));
    let read_failed = Arc::new(AtomicBool::new(false));
    let overflow_reader = Arc::clone(&overflow);
    let read_failed_reader = Arc::clone(&read_failed);
    let (reader_tx, reader_rx) = mpsc::channel();
    let reader = thread::spawn(move || {
        let result = read_bounded_stdout(stdout, overflow_reader, read_failed_reader);
        let _ = reader_tx.send(result);
    });
    drop(reader);

    let started = Instant::now();
    let outcome = loop {
        match child.try_wait() {
            Ok(Some(status)) => break WaitOutcome::Exited(status),
            Ok(None) => {
                if overflow.load(Ordering::SeqCst) {
                    kill_and_reap(&mut child);
                    break WaitOutcome::OutputCap;
                }
                if started.elapsed() >= timeout {
                    kill_and_reap(&mut child);
                    break WaitOutcome::Timeout;
                }
                thread::sleep(CHILD_POLL_INTERVAL);
            }
            Err(_) => {
                kill_and_reap(&mut child);
                break WaitOutcome::WaitError;
            }
        }
    };
    if matches!(outcome, WaitOutcome::Timeout) {
        // Never block on a grandchild that inherited stdout after the direct
        // child was killed; the detached reader drains/ends on its own.
        let _ = reader_rx.recv_timeout(Duration::from_millis(50));
        return Err(PdfExtractError::Timeout);
    }
    if matches!(outcome, WaitOutcome::WaitError) {
        return Err(PdfExtractError::Io);
    }
    let (raw, overflow_seen) = match reader_rx.recv_timeout(Duration::from_secs(2)) {
        Ok(result) => result,
        Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => {
            return Err(PdfExtractError::Io);
        }
    };

    if read_failed.load(Ordering::SeqCst) {
        return Err(PdfExtractError::Io);
    }
    match outcome {
        WaitOutcome::OutputCap => {
            if raw.is_empty() {
                return Err(PdfExtractError::EmptyOutput);
            }
            process_pdf_output(&raw, true)
        }
        WaitOutcome::Exited(status) => {
            if !status.success() {
                return Err(PdfExtractError::NonZeroExit);
            }
            if raw.is_empty() {
                return Err(PdfExtractError::EmptyOutput);
            }
            process_pdf_output(&raw, overflow_seen)
        }
        WaitOutcome::Timeout => Err(PdfExtractError::Timeout),
        WaitOutcome::WaitError => Err(PdfExtractError::Io),
    }
}

fn kill_and_reap(child: &mut Child) {
    let _ = child.kill();
    let _ = child.wait();
}

fn read_bounded_stdout(
    mut stdout: impl Read,
    overflow: Arc<AtomicBool>,
    read_failed: Arc<AtomicBool>,
) -> (Vec<u8>, bool) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => {
                let remaining = PDF_STDOUT_READ_CAP_BYTES.saturating_sub(buffer.len());
                if remaining == 0 {
                    overflow.store(true, Ordering::SeqCst);
                    continue;
                }
                let take = remaining.min(read);
                buffer.extend_from_slice(&chunk[..take]);
                if take < read {
                    overflow.store(true, Ordering::SeqCst);
                }
            }
            Err(_) => {
                read_failed.store(true, Ordering::SeqCst);
                break;
            }
        }
    }
    (buffer, overflow.load(Ordering::SeqCst))
}

fn join_bounded_pdf_pages(raw: &[u8]) -> (String, bool) {
    let mut pages: Vec<&[u8]> = raw.split(|byte| *byte == PDF_FORM_FEED).collect();
    // Poppler emits one form feed per page including the last, so the final
    // empty segment after the trailing separator is not an extra page. Every
    // other segment (including an interior/trailing empty page before that
    // separator) is counted, so an empty 101st page is still detected.
    if pages.last().is_some_and(|page| page.is_empty()) {
        pages.pop();
    }
    let page_truncated = pages.len() > MAX_PDF_PAGES;
    let mut joined = String::new();
    for page in pages.into_iter().take(MAX_PDF_PAGES) {
        let page = String::from_utf8_lossy(page);
        let page = page.trim();
        if page.is_empty() {
            continue;
        }
        if !joined.is_empty() {
            joined.push_str("\n\n");
        }
        joined.push_str(page);
    }
    (joined, page_truncated)
}

fn process_pdf_output(
    raw: &[u8],
    forced_truncated: bool,
) -> Result<PdfExtraction, PdfExtractError> {
    let (decoded, page_truncated) = join_bounded_pdf_pages(raw);
    let sanitized: String = decoded
        .chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect();
    let trimmed = sanitized.trim();
    if trimmed.is_empty() {
        return Err(PdfExtractError::EmptyOutput);
    }
    let total_chars = trimmed.chars().count();
    let by_chars = total_chars > MAX_PDF_TEXT_CHARS;
    let truncated = forced_truncated || page_truncated || by_chars;
    let mut text = if by_chars {
        trimmed.chars().take(MAX_PDF_TEXT_CHARS).collect::<String>()
    } else {
        trimmed.to_owned()
    };
    let chars = text.chars().count();
    if truncated {
        text.push_str("\n\n");
        text.push_str(PDF_TRUNCATION_MARKER);
    }
    Ok(PdfExtraction {
        text,
        chars,
        truncated,
    })
}

/// Test-only deterministic extractor used by dialogue/poller tests.
#[cfg(test)]
#[derive(Clone)]
pub(crate) struct FakePdfExtractor {
    result: Result<PdfExtraction, PdfExtractError>,
}

#[cfg(test)]
impl FakePdfExtractor {
    pub(crate) fn success(text: impl Into<String>) -> Self {
        let text = text.into();
        let chars = text.chars().count();
        Self {
            result: Ok(PdfExtraction {
                text,
                chars,
                truncated: false,
            }),
        }
    }

    pub(crate) fn success_truncated(text: impl Into<String>) -> Self {
        let text = text.into();
        let chars = text.chars().count();
        Self {
            result: Ok(PdfExtraction {
                text,
                chars,
                truncated: true,
            }),
        }
    }

    pub(crate) fn failure(error: PdfExtractError) -> Self {
        Self { result: Err(error) }
    }
}

#[cfg(test)]
impl PdfExtractor for FakePdfExtractor {
    fn extract(&self, _pdf_bytes: &[u8]) -> Result<PdfExtraction, PdfExtractError> {
        self.result.clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn temp_dir() -> tempfile::TempDir {
        tempfile::tempdir().expect("temp dir")
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write script");
        let mut permissions = fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o700);
        fs::set_permissions(&path, permissions).expect("chmod script");
        path
    }

    fn valid_pdf() -> Vec<u8> {
        b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n%%EOF\n".to_vec()
    }

    fn assert_dir_empty(dir: &Path) {
        let entries: Vec<_> = fs::read_dir(dir)
            .expect("read temp dir")
            .map(|entry| entry.expect("entry").file_name())
            .collect();
        assert!(entries.is_empty(), "temp files left behind: {entries:?}");
    }

    #[test]
    fn command_uses_fixed_argv_no_shell_and_minimal_environment() {
        let path = Path::new("/tmp/private-input.pdf");
        let command = pdftotext_command(OsStr::new(PDFTOTEXT_PROGRAM), path);
        assert_eq!(command.get_program(), PDFTOTEXT_PROGRAM);
        let args: Vec<_> = command
            .get_args()
            .map(|arg| arg.to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            args,
            vec![
                "-q",
                "-enc",
                "UTF-8",
                "-f",
                "1",
                "-l",
                "101",
                "/tmp/private-input.pdf",
                "-"
            ]
        );
        let envs: Vec<_> = command
            .get_envs()
            .map(|(key, value)| {
                (
                    key.to_string_lossy().into_owned(),
                    value.map(|value| value.to_string_lossy().into_owned()),
                )
            })
            .collect();
        assert_eq!(
            envs,
            vec![("PATH".to_owned(), Some(PDFTOTEXT_MINIMAL_PATH.to_owned()))]
        );
        assert!(!args.iter().any(|arg| arg == "sh" || arg == "-c"));
        assert!(!command.get_program().to_string_lossy().contains("sh"));
        assert_eq!(MAX_PDF_PAGES, 100);
        assert_eq!(PDF_PAGE_PROBE_PAGES, 101);
        assert_eq!(MAX_PDF_TEXT_CHARS, 100_000);
        assert_eq!(PDF_EXTRACT_TIMEOUT_SECS, 10);
    }

    #[test]
    fn temp_file_is_private_unique_and_removed_on_drop() {
        let dir = temp_dir();
        let first = TempPdfFile::create(&valid_pdf(), dir.path()).expect("first temp");
        let second = TempPdfFile::create(&valid_pdf(), dir.path()).expect("second temp");
        assert_ne!(first.path(), second.path());
        let mode = fs::metadata(first.path())
            .expect("metadata")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);
        let first_path = first.path().to_path_buf();
        drop(first);
        assert!(!first_path.exists());
        drop(second);
        assert_dir_empty(dir.path());
    }

    #[test]
    fn extracts_text_and_strips_control_characters() {
        let dir = temp_dir();
        let program = script(
            dir.path(),
            "fake-pdftotext",
            r"printf '  Hello PDF\000\003\tworld\nsecond line\r\n  '",
        );
        let input_dir = dir.path().join("input");
        fs::create_dir(&input_dir).expect("input dir");
        let extractor = LocalPdfExtractor::with_program_for_test(
            program,
            input_dir.clone(),
            Duration::from_secs(2),
        );
        let extraction = extractor
            .extract(&valid_pdf())
            .expect("extraction succeeds");
        assert_eq!(extraction.text, "Hello PDF\tworld\nsecond line");
        assert!(!extraction.truncated);
        assert_eq!(extraction.chars, extraction.text.chars().count());
        let debug = format!("{extraction:?}");
        assert!(!debug.contains("Hello PDF"), "{debug}");
        assert!(debug.contains("[REDACTED]"), "{debug}");
        assert!(!extraction.text.contains('\0'));
        assert!(!extraction.text.contains('\u{3}'));
        assert!(!extraction.text.contains('\r'));
        assert_dir_empty(&input_dir);
    }

    #[test]
    fn character_cap_truncates_on_utf8_boundary_and_appends_marker() {
        let mut input = "a".repeat(MAX_PDF_TEXT_CHARS - 1);
        input.push('é'); // multi-byte character straddling the cap
        input.push_str("tail");
        let extraction = process_pdf_output(input.as_bytes(), false).expect("bounded output");
        assert!(extraction.truncated);
        assert_eq!(extraction.chars, MAX_PDF_TEXT_CHARS);
        assert!(
            extraction
                .text
                .starts_with(&"a".repeat(MAX_PDF_TEXT_CHARS - 1))
        );
        assert!(
            extraction
                .text
                .ends_with(&format!("\n\n{PDF_TRUNCATION_MARKER}"))
        );
        assert_eq!(extraction.text.matches(PDF_TRUNCATION_MARKER).count(), 1);
        let body = extraction
            .text
            .split_once("\n\n")
            .expect("body and marker")
            .0;
        assert_eq!(body.chars().count(), MAX_PDF_TEXT_CHARS);
        assert!(extraction.text.is_char_boundary(extraction.text.len()));
    }

    #[test]
    fn raw_output_cap_terminates_truncates_and_cleans_up() {
        let dir = temp_dir();
        let program = script(
            dir.path(),
            "fake-pdftotext-large",
            "head -c 1100000 /dev/zero | tr '\\000' 'a'",
        );
        let input_dir = dir.path().join("input");
        fs::create_dir(&input_dir).expect("input dir");
        let extractor = LocalPdfExtractor::with_program_for_test(
            program,
            input_dir.clone(),
            Duration::from_secs(5),
        );
        let extraction = extractor
            .extract(&valid_pdf())
            .expect("truncated extraction");
        assert!(extraction.truncated);
        assert_eq!(extraction.chars, MAX_PDF_TEXT_CHARS);
        assert!(
            extraction
                .text
                .ends_with(&format!("\n\n{PDF_TRUNCATION_MARKER}"))
        );
        assert_eq!(extraction.text.matches(PDF_TRUNCATION_MARKER).count(), 1);
        assert_dir_empty(&input_dir);
    }

    fn paged_raw(pages: &[&str], trailing_form_feed: bool) -> Vec<u8> {
        let mut raw = Vec::new();
        for (index, page) in pages.iter().enumerate() {
            if index > 0 {
                raw.push(PDF_FORM_FEED);
            }
            raw.extend_from_slice(page.as_bytes());
        }
        if trailing_form_feed {
            raw.push(PDF_FORM_FEED);
        }
        raw
    }

    #[test]
    fn exactly_100_pages_has_no_truncation_marker() {
        let pages: Vec<String> = (1..=MAX_PDF_PAGES)
            .map(|index| format!("Page {index} content"))
            .collect();
        let page_refs: Vec<&str> = pages.iter().map(String::as_str).collect();
        for trailing in [true, false] {
            let raw = paged_raw(&page_refs, trailing);
            let extraction = process_pdf_output(&raw, false).expect("100 pages");
            assert!(!extraction.truncated, "trailing={trailing}");
            assert!(!extraction.text.contains(PDF_TRUNCATION_MARKER));
            assert!(!extraction.text.contains('\u{c}'));
            assert!(extraction.text.contains("Page 1 content"));
            assert!(extraction.text.contains("Page 100 content"));
            assert!(extraction.text.contains("Page 1 content\n\nPage 2 content"));
        }
    }

    #[test]
    fn page_101_is_excluded_and_marks_truncation_once() {
        let mut pages: Vec<String> = (1..=MAX_PDF_PAGES)
            .map(|index| format!("Page {index} content"))
            .collect();
        pages.push("SECRET_PAGE_101_TEXT".to_owned());
        pages.push("SECRET_PAGE_102_TEXT".to_owned());
        let page_refs: Vec<&str> = pages.iter().map(String::as_str).collect();
        let raw = paged_raw(&page_refs, true);
        let extraction = process_pdf_output(&raw, false).expect("truncated pages");
        assert!(extraction.truncated);
        assert_eq!(extraction.text.matches(PDF_TRUNCATION_MARKER).count(), 1);
        assert!(extraction.text.contains("Page 100 content"));
        assert!(!extraction.text.contains("SECRET_PAGE_101_TEXT"));
        assert!(!extraction.text.contains("SECRET_PAGE_102_TEXT"));
        assert!(!extraction.text.contains('\u{c}'));
        assert!(
            extraction
                .text
                .ends_with(&format!("\n\n{PDF_TRUNCATION_MARKER}"))
        );
        assert_eq!(
            extraction.chars,
            extraction
                .text
                .trim_end_matches(&format!("\n\n{PDF_TRUNCATION_MARKER}"))
                .chars()
                .count()
        );
    }

    #[test]
    fn empty_101st_page_is_detected_and_marks_truncation() {
        let pages: Vec<String> = (1..=MAX_PDF_PAGES)
            .map(|index| format!("Page {index} content"))
            .collect();
        let mut page_refs: Vec<&str> = pages.iter().map(String::as_str).collect();
        page_refs.push(""); // 101st page exists but has no extracted text
        let raw = paged_raw(&page_refs, true);
        let extraction = process_pdf_output(&raw, false).expect("empty 101st page");
        assert!(extraction.truncated);
        assert_eq!(extraction.text.matches(PDF_TRUNCATION_MARKER).count(), 1);
        assert!(extraction.text.contains("Page 100 content"));
        assert!(
            extraction
                .text
                .ends_with(&format!("\n\n{PDF_TRUNCATION_MARKER}"))
        );
    }

    #[test]
    fn page_separation_and_controls_are_sanitized_without_form_feeds() {
        let raw = paged_raw(&["First\0 page\r", "Second\u{7} page\ttext"], true);
        let extraction = process_pdf_output(&raw, false).expect("two pages");
        assert_eq!(extraction.text, "First page\n\nSecond page\ttext");
        assert!(!extraction.truncated);
        assert!(!extraction.text.contains('\u{c}'));
        assert!(!extraction.text.contains('\0'));
        assert!(!extraction.text.contains('\r'));
    }

    #[test]
    fn page_and_character_caps_append_marker_once() {
        let blocks: Vec<String> = (1..=MAX_PDF_PAGES)
            .map(|index| format!("p{index}:{}", "x".repeat(1_500)))
            .collect();
        let mut page_refs: Vec<&str> = blocks.iter().map(String::as_str).collect();
        page_refs.push("SECRET_PAGE_101");
        let raw = paged_raw(&page_refs, true);
        let extraction = process_pdf_output(&raw, false).expect("page+char cap");
        assert!(extraction.truncated);
        assert_eq!(extraction.chars, MAX_PDF_TEXT_CHARS);
        assert_eq!(extraction.text.matches(PDF_TRUNCATION_MARKER).count(), 1);
        assert!(!extraction.text.contains("SECRET_PAGE_101"));
        assert!(
            extraction
                .text
                .ends_with(&format!("\n\n{PDF_TRUNCATION_MARKER}"))
        );
    }

    #[test]
    fn timeout_kills_reaps_and_cleans_up_temp_file() {
        let dir = temp_dir();
        let program = script(dir.path(), "fake-pdftotext-slow", "exec sleep 5");
        let input_dir = dir.path().join("input");
        fs::create_dir(&input_dir).expect("input dir");
        let extractor = LocalPdfExtractor::with_program_for_test(
            program,
            input_dir.clone(),
            Duration::from_millis(50),
        );
        let started = Instant::now();
        let error = extractor.extract(&valid_pdf()).expect_err("timeout");
        assert_eq!(error, PdfExtractError::Timeout);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_dir_empty(&input_dir);
    }

    #[test]
    fn missing_binary_nonzero_and_empty_outputs_fail_with_static_errors() {
        let dir = temp_dir();
        let input_dir = dir.path().join("input");
        fs::create_dir(&input_dir).expect("input dir");

        let missing = dir.path().join("does-not-exist");
        let extractor = LocalPdfExtractor::with_program_for_test(
            missing,
            input_dir.clone(),
            Duration::from_secs(1),
        );
        assert_eq!(
            extractor.extract(&valid_pdf()).expect_err("missing binary"),
            PdfExtractError::MissingBinary
        );
        assert_dir_empty(&input_dir);

        let nonzero = script(dir.path(), "fake-nonzero", "printf 'partial'; exit 2");
        let extractor = LocalPdfExtractor::with_program_for_test(
            nonzero,
            input_dir.clone(),
            Duration::from_secs(1),
        );
        assert_eq!(
            extractor.extract(&valid_pdf()).expect_err("nonzero"),
            PdfExtractError::NonZeroExit
        );
        assert_eq!(PdfExtractError::NonZeroExit.kind(), "non_zero_exit");
        assert_dir_empty(&input_dir);

        let whitespace = script(dir.path(), "fake-whitespace", r"printf ' \n\t  '");
        let extractor = LocalPdfExtractor::with_program_for_test(
            whitespace,
            input_dir.clone(),
            Duration::from_secs(1),
        );
        assert_eq!(
            extractor.extract(&valid_pdf()).expect_err("empty output"),
            PdfExtractError::EmptyOutput
        );
        assert_dir_empty(&input_dir);

        let empty_script = script(dir.path(), "fake-empty", "exit 0");
        let extractor = LocalPdfExtractor::with_program_for_test(
            empty_script,
            input_dir.clone(),
            Duration::from_secs(1),
        );
        assert_eq!(
            extractor.extract(&valid_pdf()).expect_err("empty output"),
            PdfExtractError::EmptyOutput
        );
        assert_dir_empty(&input_dir);

        let bad_input = LocalPdfExtractor::with_program_for_test(
            dir.path().join("unused"),
            input_dir.clone(),
            Duration::from_secs(1),
        );
        assert_eq!(
            bad_input.extract(b"not a pdf").expect_err("invalid input"),
            PdfExtractError::InvalidInput
        );
        assert_dir_empty(&input_dir);
    }
}
