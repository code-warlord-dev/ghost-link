//! Minimal systemd notification (`sd_notify`) and watchdog support.
//!
//! Datagrams are sent with `std::os::unix::net::UnixDatagram` to the socket
//! named by `NOTIFY_SOCKET`, either a filesystem path or the Linux abstract
//! namespace (`@name`). No unsafe code or external crate is required. When the
//! environment variables are absent (local development and tests), notify and
//! watchdog are no-ops. Notification failures never fail the daemon or a run
//! and are logged once with static metadata only.

use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::UnixDatagram;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[cfg(target_os = "linux")]
use std::os::linux::net::SocketAddrExt;
#[cfg(target_os = "linux")]
use std::os::unix::net::SocketAddr;

use crate::lifecycle::ShutdownSignal;

/// Environment variable naming the systemd notify socket.
pub(crate) const NOTIFY_SOCKET_ENV: &str = "NOTIFY_SOCKET";
/// Environment variable carrying the watchdog timeout in microseconds.
pub(crate) const WATCHDOG_USEC_ENV: &str = "WATCHDOG_USEC";
/// Environment variable carrying the watchdog target process ID.
pub(crate) const WATCHDOG_PID_ENV: &str = "WATCHDOG_PID";
/// Maximum accepted notification datagram size in bytes.
pub(crate) const MAX_NOTIFY_MESSAGE_BYTES: usize = 4096;
/// Maximum Unix socket path/abstract-name payload length (without `@`).
const MAX_UNIX_SOCKET_ADDRESS_BYTES: usize = 107;
/// Minimum interval between watchdog pings (never ping more than once a second).
pub(crate) const MIN_WATCHDOG_PING_INTERVAL: Duration = Duration::from_secs(1);
/// Maximum interval between watchdog pings (one hour bound for extreme env values).
pub(crate) const MAX_WATCHDOG_PING_INTERVAL: Duration = Duration::from_secs(3600);

/// Static state assignments understood by the systemd notify protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotifyState {
    /// Startup completed; systemd may begin the watchdog timer.
    Ready,
    /// Graceful shutdown started.
    Stopping,
    /// Watchdog keep-alive ping.
    Watchdog,
}

impl NotifyState {
    /// Returns the wire-format state assignment (without trailing newline).
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::Ready => "READY=1",
            Self::Stopping => "STOPPING=1",
            Self::Watchdog => "WATCHDOG=1",
        }
    }

    /// Returns a static log-safe state name.
    pub(crate) const fn log_name(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::Stopping => "stopping",
            Self::Watchdog => "watchdog",
        }
    }
}

/// Outcome of a low-level notification send attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SendOutcome {
    /// `NOTIFY_SOCKET` is not configured; nothing was sent.
    Disabled,
    /// The datagram was sent to the configured notify socket.
    Sent,
}

/// Invalid `NOTIFY_SOCKET` value; no raw value is retained or logged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotifyConfigError {
    /// Empty path or abstract name.
    Empty,
    /// `@` without an abstract name.
    EmptyAbstractName,
    /// Embedded NUL byte.
    NulByte,
    /// Address exceeds the Unix socket address limit.
    TooLong,
    /// Filesystem path is not absolute.
    NotAbsolutePath,
}

impl NotifyConfigError {
    /// Static error kind for sanitized logs.
    pub(crate) const fn kind(self) -> &'static str {
        match self {
            Self::Empty => "empty_socket",
            Self::EmptyAbstractName => "empty_abstract_name",
            Self::NulByte => "nul_byte",
            Self::TooLong => "socket_address_too_long",
            Self::NotAbsolutePath => "not_absolute_path",
        }
    }
}

/// Notification send/configuration error; logs only [`Self::kind`].
#[derive(Debug)]
pub(crate) enum NotifyError {
    /// Invalid `NOTIFY_SOCKET` value.
    Config(NotifyConfigError),
    /// Message is empty or exceeds [`MAX_NOTIFY_MESSAGE_BYTES`].
    InvalidMessageLength,
    /// Sending the datagram failed.
    Io(std::io::Error),
    /// Abstract sockets are only implemented on Linux.
    #[cfg(not(target_os = "linux"))]
    UnsupportedAbstractSocket,
}

impl NotifyError {
    /// Static error kind without raw OS messages or paths.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Self::Config(error) => error.kind(),
            Self::InvalidMessageLength => "invalid_message_length",
            Self::Io(error) => io_error_kind(error),
            #[cfg(not(target_os = "linux"))]
            Self::UnsupportedAbstractSocket => "unsupported_abstract_socket",
        }
    }
}

impl From<NotifyConfigError> for NotifyError {
    fn from(error: NotifyConfigError) -> Self {
        Self::Config(error)
    }
}

/// Maps an I/O error into a static, content-free kind string.
pub(crate) fn io_error_kind(error: &std::io::Error) -> &'static str {
    use std::io::ErrorKind;
    match error.kind() {
        ErrorKind::NotFound => "not_found",
        ErrorKind::PermissionDenied => "permission_denied",
        ErrorKind::ConnectionRefused => "connection_refused",
        ErrorKind::ConnectionReset => "connection_reset",
        ErrorKind::NotConnected => "not_connected",
        ErrorKind::AddrInUse => "address_in_use",
        ErrorKind::AddrNotAvailable => "address_not_available",
        ErrorKind::InvalidInput => "invalid_input",
        ErrorKind::TimedOut => "timed_out",
        ErrorKind::WouldBlock => "would_block",
        ErrorKind::BrokenPipe => "broken_pipe",
        ErrorKind::AlreadyExists => "already_exists",
        _ => "io_error",
    }
}

/// Parsed `NOTIFY_SOCKET` destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum NotifyTarget {
    /// Filesystem Unix datagram socket path.
    Path(PathBuf),
    /// Linux abstract-namespace socket name (bytes after `@`).
    Abstract(Vec<u8>),
}

impl NotifyTarget {
    /// Parses a non-empty `NOTIFY_SOCKET` value.
    pub(crate) fn parse(value: &OsStr) -> Result<Self, NotifyConfigError> {
        let bytes = value.as_bytes();
        if bytes.is_empty() {
            return Err(NotifyConfigError::Empty);
        }
        if let Some(name) = bytes.strip_prefix(b"@") {
            if name.is_empty() {
                return Err(NotifyConfigError::EmptyAbstractName);
            }
            if name.len() > MAX_UNIX_SOCKET_ADDRESS_BYTES {
                return Err(NotifyConfigError::TooLong);
            }
            if name.contains(&0) {
                return Err(NotifyConfigError::NulByte);
            }
            return Ok(Self::Abstract(name.to_vec()));
        }
        if bytes.contains(&0) {
            return Err(NotifyConfigError::NulByte);
        }
        if !bytes.starts_with(b"/") {
            return Err(NotifyConfigError::NotAbsolutePath);
        }
        if bytes.len() > MAX_UNIX_SOCKET_ADDRESS_BYTES {
            return Err(NotifyConfigError::TooLong);
        }
        Ok(Self::Path(PathBuf::from(value)))
    }
}

/// Minimal systemd notifier with one-time sanitized error logging.
#[derive(Clone, Debug)]
pub(crate) struct Notifier {
    target: Option<NotifyTarget>,
    error_logged: Arc<AtomicBool>,
}

impl Notifier {
    /// Builds a disabled notifier (no-op).
    pub(crate) fn disabled() -> Self {
        Self {
            target: None,
            error_logged: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Builds a notifier for an explicit target (used by tests).
    pub(crate) fn with_target(target: Option<NotifyTarget>) -> Self {
        Self {
            target,
            error_logged: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Reads `NOTIFY_SOCKET`; missing or empty disables notifications. Invalid
    /// values are logged once with a static error kind and disable notify.
    pub(crate) fn from_env() -> Self {
        let value = std::env::var_os(NOTIFY_SOCKET_ENV);
        match parse_notify_env(value.as_deref()) {
            Ok(target) => Self::with_target(target),
            Err(error) => {
                tracing::warn!(
                    error_kind = error.kind(),
                    "NOTIFY_SOCKET is invalid; systemd notifications disabled"
                );
                Self::disabled()
            }
        }
    }

    /// Returns whether a notify target is configured.
    #[cfg(test)]
    pub(crate) fn is_enabled(&self) -> bool {
        self.target.is_some()
    }

    /// Sends a state assignment, logging the first failure at warn level with
    /// static metadata only. Never panics or blocks on retries.
    pub(crate) fn notify(&self, state: NotifyState) {
        if let Err(error) = self.try_send_state(state)
            && !self.error_logged.swap(true, Ordering::SeqCst)
        {
            tracing::warn!(
                state = state.log_name(),
                error_kind = error.kind(),
                "systemd notification failed; continuing without notify"
            );
        }
    }

    /// Sends a known state assignment without logging.
    pub(crate) fn try_send_state(&self, state: NotifyState) -> Result<SendOutcome, NotifyError> {
        self.try_send_message(state.message())
    }

    /// Sends one datagram to the configured socket without logging.
    pub(crate) fn try_send_message(&self, message: &str) -> Result<SendOutcome, NotifyError> {
        if message.is_empty() || message.len() > MAX_NOTIFY_MESSAGE_BYTES {
            return Err(NotifyError::InvalidMessageLength);
        }
        let Some(target) = self.target.as_ref() else {
            return Ok(SendOutcome::Disabled);
        };
        let socket = UnixDatagram::unbound().map_err(NotifyError::Io)?;
        match target {
            NotifyTarget::Path(path) => {
                socket
                    .send_to(message.as_bytes(), path)
                    .map_err(NotifyError::Io)?;
                Ok(SendOutcome::Sent)
            }
            NotifyTarget::Abstract(name) => {
                #[cfg(target_os = "linux")]
                {
                    let address = SocketAddr::from_abstract_name(name).map_err(NotifyError::Io)?;
                    socket
                        .send_to_addr(message.as_bytes(), &address)
                        .map_err(NotifyError::Io)?;
                    Ok(SendOutcome::Sent)
                }
                #[cfg(not(target_os = "linux"))]
                {
                    let _ = (name, socket);
                    Err(NotifyError::UnsupportedAbstractSocket)
                }
            }
        }
    }
}

fn parse_notify_env(value: Option<&OsStr>) -> Result<Option<NotifyTarget>, NotifyError> {
    match value {
        None => Ok(None),
        Some(value) if value.is_empty() => Ok(None),
        Some(value) => NotifyTarget::parse(value)
            .map(Some)
            .map_err(NotifyError::Config),
    }
}

/// Parsed watchdog configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WatchdogConfig {
    /// Safe keep-alive interval derived from `WATCHDOG_USEC`.
    pub(crate) interval: Duration,
}

fn parse_decimal_u64(value: &OsStr) -> Option<u64> {
    let text = value.to_str()?.trim();
    if text.is_empty() || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>().ok()
}

/// Computes the bounded ping interval for a positive `WATCHDOG_USEC` value:
/// `usec / 3`, at least one second and at most one hour.
pub(crate) fn watchdog_interval(usec: u64) -> Option<Duration> {
    if usec == 0 {
        return None;
    }
    let third_micros = (usec / 3).max(1);
    Some(
        Duration::from_micros(third_micros)
            .max(MIN_WATCHDOG_PING_INTERVAL)
            .min(MAX_WATCHDOG_PING_INTERVAL),
    )
}

/// Parses watchdog settings without reading the process environment.
///
/// Invalid/zero `WATCHDOG_USEC`, malformed `WATCHDOG_PID`, or a `WATCHDOG_PID`
/// that does not match `current_pid` disable the watchdog.
pub(crate) fn parse_watchdog_config(
    watchdog_usec: Option<&OsStr>,
    watchdog_pid: Option<&OsStr>,
    current_pid: u32,
) -> Option<WatchdogConfig> {
    let usec = parse_decimal_u64(watchdog_usec?)?;
    if let Some(pid) = watchdog_pid {
        let pid = parse_decimal_u64(pid)?;
        if pid != u64::from(current_pid) {
            return None;
        }
    }
    Some(WatchdogConfig {
        interval: watchdog_interval(usec)?,
    })
}

/// Reads `WATCHDOG_USEC`/`WATCHDOG_PID` from the environment. Invalid or
/// mismatched values disable the watchdog and log a single static warning.
pub(crate) fn watchdog_config_from_env() -> Option<WatchdogConfig> {
    let usec = std::env::var_os(WATCHDOG_USEC_ENV);
    let pid = std::env::var_os(WATCHDOG_PID_ENV);
    let config = parse_watchdog_config(usec.as_deref(), pid.as_deref(), std::process::id());
    if usec.is_some() && config.is_none() {
        tracing::warn!(
            "watchdog environment is invalid or targets another process; watchdog disabled"
        );
    }
    config
}

/// Periodically sends `WATCHDOG=1` until shutdown is requested.
pub(crate) async fn watchdog_loop(
    notifier: Notifier,
    interval: Duration,
    mut shutdown: ShutdownSignal,
) {
    loop {
        tokio::select! {
            () = shutdown.requested() => break,
            () = tokio::time::sleep(interval) => {
                notifier.notify(NotifyState::Watchdog);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::os::unix::net::UnixDatagram;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    use tempfile::tempdir;

    use super::*;
    use crate::lifecycle::shutdown_channel;
    use crate::test_support::LogCapture;

    static ABSTRACT_COUNTER: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn state_messages_are_stable_wire_assignments() {
        assert_eq!(NotifyState::Ready.message(), "READY=1");
        assert_eq!(NotifyState::Stopping.message(), "STOPPING=1");
        assert_eq!(NotifyState::Watchdog.message(), "WATCHDOG=1");
        assert_eq!(NotifyState::Ready.log_name(), "ready");
        assert_eq!(NotifyState::Stopping.log_name(), "stopping");
        assert_eq!(NotifyState::Watchdog.log_name(), "watchdog");
    }

    #[test]
    fn target_parsing_accepts_path_and_abstract_and_rejects_invalid() {
        assert_eq!(
            NotifyTarget::parse(OsStr::new("/run/systemd/notify")),
            Ok(NotifyTarget::Path(PathBuf::from("/run/systemd/notify")))
        );
        assert_eq!(
            NotifyTarget::parse(OsStr::new("@ghostlink/notify")),
            Ok(NotifyTarget::Abstract(b"ghostlink/notify".to_vec()))
        );
        assert_eq!(
            NotifyTarget::parse(OsStr::new("")),
            Err(NotifyConfigError::Empty)
        );
        assert_eq!(
            NotifyTarget::parse(OsStr::new("@")),
            Err(NotifyConfigError::EmptyAbstractName)
        );
        assert_eq!(
            NotifyTarget::parse(OsStr::new("relative.sock")),
            Err(NotifyConfigError::NotAbsolutePath)
        );
        let nul = OsString::from_vec(b"/run/nul\0sock".to_vec());
        assert_eq!(NotifyTarget::parse(&nul), Err(NotifyConfigError::NulByte));
        let long_path = format!("/{}", "a".repeat(MAX_UNIX_SOCKET_ADDRESS_BYTES));
        assert_eq!(
            NotifyTarget::parse(OsStr::new(&long_path)),
            Err(NotifyConfigError::TooLong)
        );
        let max_path = format!("/{}", "a".repeat(MAX_UNIX_SOCKET_ADDRESS_BYTES - 1));
        assert!(matches!(
            NotifyTarget::parse(OsStr::new(&max_path)),
            Ok(NotifyTarget::Path(_))
        ));
        let long_abstract = format!("@{}", "a".repeat(MAX_UNIX_SOCKET_ADDRESS_BYTES + 1));
        assert_eq!(
            NotifyTarget::parse(OsStr::new(&long_abstract)),
            Err(NotifyConfigError::TooLong)
        );
        assert_eq!(parse_notify_env(None).expect("unset"), None);
        assert_eq!(
            parse_notify_env(Some(OsStr::new(""))).expect("empty disabled"),
            None
        );
    }

    #[test]
    fn notifier_sends_states_to_path_socket() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("notify.sock");
        let receiver = UnixDatagram::bind(&path).expect("bind receiver");
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("read timeout");
        let target = NotifyTarget::parse(path.as_os_str()).expect("parse path");
        let notifier = Notifier::with_target(Some(target));
        assert!(notifier.is_enabled());

        let mut buffer = [0u8; 64];
        for state in [
            NotifyState::Ready,
            NotifyState::Stopping,
            NotifyState::Watchdog,
        ] {
            assert_eq!(
                notifier.try_send_state(state).expect("send"),
                SendOutcome::Sent
            );
            let received = receiver.recv(&mut buffer).expect("recv");
            assert_eq!(&buffer[..received], state.message().as_bytes());
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn notifier_sends_states_to_abstract_socket() {
        let unique = ABSTRACT_COUNTER.fetch_add(1, Ordering::SeqCst);
        let name = format!("ghostlink-notify-test-{}-{unique}", std::process::id());
        let address = SocketAddr::from_abstract_name(name.as_bytes()).expect("abstract addr");
        let receiver = UnixDatagram::bind_addr(&address).expect("bind abstract receiver");
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("read timeout");
        let target = NotifyTarget::parse(OsStr::new(&format!("@{name}"))).expect("parse abstract");
        let notifier = Notifier::with_target(Some(target));

        assert_eq!(
            notifier.try_send_state(NotifyState::Ready).expect("send"),
            SendOutcome::Sent
        );
        let mut buffer = [0u8; 64];
        let received = receiver.recv(&mut buffer).expect("recv");
        assert_eq!(&buffer[..received], b"READY=1");
    }

    #[test]
    fn disabled_notifier_is_noop_and_message_length_is_capped() {
        let notifier = Notifier::disabled();
        assert!(!notifier.is_enabled());
        assert_eq!(
            notifier.try_send_state(NotifyState::Ready).expect("noop"),
            SendOutcome::Disabled
        );
        assert!(matches!(
            notifier.try_send_message(""),
            Err(NotifyError::InvalidMessageLength)
        ));
        let oversized = "x".repeat(MAX_NOTIFY_MESSAGE_BYTES + 1);
        assert!(matches!(
            notifier.try_send_message(&oversized),
            Err(NotifyError::InvalidMessageLength)
        ));
        let max = "x".repeat(MAX_NOTIFY_MESSAGE_BYTES);
        assert_eq!(
            notifier.try_send_message(&max).expect("disabled cap"),
            SendOutcome::Disabled
        );
    }

    #[test]
    fn notify_failure_is_logged_once_without_socket_path_or_payload() {
        let dir = tempdir().expect("tempdir");
        let missing = dir.path().join("missing.sock");
        let target = NotifyTarget::Path(missing.clone());
        let notifier = Notifier::with_target(Some(target));
        assert!(matches!(
            notifier.try_send_state(NotifyState::Ready),
            Err(NotifyError::Io(_))
        ));

        let logs = LogCapture::start();
        notifier.notify(NotifyState::Ready);
        notifier.notify(NotifyState::Watchdog);
        let captured = logs.contents();
        assert_eq!(
            captured.matches("systemd notification failed").count(),
            1,
            "{captured}"
        );
        assert!(captured.contains("error_kind=\"not_found\""), "{captured}");
        assert!(captured.contains("state=\"ready\""), "{captured}");
        assert!(!captured.contains("missing.sock"), "{captured}");
        assert!(!captured.contains("READY=1"), "{captured}");
    }

    #[test]
    fn watchdog_interval_uses_third_bounded_between_one_second_and_one_hour() {
        assert_eq!(watchdog_interval(0), None);
        assert_eq!(watchdog_interval(60_000_000), Some(Duration::from_secs(20)));
        assert_eq!(watchdog_interval(9_000_000), Some(Duration::from_secs(3)));
        assert_eq!(watchdog_interval(3_000_000), Some(Duration::from_secs(1)));
        assert_eq!(
            watchdog_interval(1_500_000),
            Some(MIN_WATCHDOG_PING_INTERVAL)
        );
        assert_eq!(watchdog_interval(1), Some(MIN_WATCHDOG_PING_INTERVAL));
        assert_eq!(watchdog_interval(2), Some(MIN_WATCHDOG_PING_INTERVAL));
        assert_eq!(
            watchdog_interval(u64::MAX),
            Some(MAX_WATCHDOG_PING_INTERVAL)
        );
        assert_eq!(
            watchdog_interval(86_400_000_000),
            Some(Duration::from_secs(3600))
        );
    }

    #[test]
    fn watchdog_config_respects_pid_and_rejects_invalid_values() {
        let usec = OsStr::new("60000000");
        let config = parse_watchdog_config(Some(usec), None, 42).expect("config");
        assert_eq!(config.interval, Duration::from_secs(20));
        assert_eq!(
            parse_watchdog_config(Some(usec), Some(OsStr::new("42")), 42),
            Some(config)
        );
        assert_eq!(
            parse_watchdog_config(Some(usec), Some(OsStr::new("43")), 42),
            None
        );
        assert_eq!(
            parse_watchdog_config(Some(usec), Some(OsStr::new("not-a-pid")), 42),
            None
        );
        assert_eq!(
            parse_watchdog_config(Some(usec), Some(OsStr::new("0")), 42),
            None
        );
        for invalid in ["", "0", "-5", "60x", "1.5", "18446744073709551616"] {
            assert_eq!(
                parse_watchdog_config(Some(OsStr::new(invalid)), None, 42),
                None,
                "invalid usec {invalid:?}"
            );
        }
        assert_eq!(parse_watchdog_config(None, None, 42), None);
        let non_utf8 = OsString::from_vec(vec![0xff, 0xfe]);
        assert_eq!(parse_watchdog_config(Some(&non_utf8), None, 42), None);
        assert_eq!(
            parse_watchdog_config(Some(OsStr::new(" 60000000 ")), None, 42),
            Some(config)
        );
    }

    #[tokio::test]
    async fn watchdog_loop_sends_pings_and_stops_on_shutdown() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("watchdog.sock");
        let receiver = UnixDatagram::bind(&path).expect("bind receiver");
        receiver.set_nonblocking(true).expect("nonblocking");
        let target = NotifyTarget::parse(path.as_os_str()).expect("parse");
        let notifier = Notifier::with_target(Some(target));
        let (handle, signal) = shutdown_channel();
        let task = tokio::spawn(watchdog_loop(notifier, Duration::from_millis(10), signal));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        let mut pings = 0usize;
        let mut buffer = [0u8; 64];
        while pings < 2 {
            assert!(
                tokio::time::Instant::now() < deadline,
                "watchdog did not ping in time"
            );
            match receiver.recv(&mut buffer) {
                Ok(received) => {
                    assert_eq!(&buffer[..received], b"WATCHDOG=1");
                    pings += 1;
                }
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                Err(error) => panic!("receive watchdog ping: {error}"),
            }
        }

        handle.trigger();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("watchdog task stops")
            .expect("join watchdog");
    }
}
