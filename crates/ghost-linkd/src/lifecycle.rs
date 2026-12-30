//! Process lifecycle helpers: shutdown signaling, termination signals,
//! clean-shutdown markers, and restart-after-crash notices.
//!
//! Lifecycle markers live in the schema v8 `runtime_state` table as small
//! numeric values (`clean_shutdown`: `0` while running or after an unclean
//! exit, `1` after a graceful stop; `last_started_at`: start time in Unix
//! milliseconds). No schema migration is required. Notice text is static and
//! content-free; logs carry counts and static statuses only.

use std::sync::{Arc, Mutex};

use ghost_link_store::{
    NewOutboxMessage, RUNTIME_STATE_CLEAN_SHUTDOWN, RUNTIME_STATE_LAST_STARTED_AT, Store,
    StoreError,
};
use tokio::sync::watch;

use crate::dialogue::lock_store;

/// Runtime-state value for a running daemon or an unclean previous exit.
pub(crate) const CLEAN_SHUTDOWN_UNSET: i64 = 0;
/// Runtime-state value written after a graceful shutdown.
pub(crate) const CLEAN_SHUTDOWN_CLEAN: i64 = 1;

/// Static content-free notice sent once after an unexpected shutdown.
pub(crate) const RESTART_AFTER_CRASH_NOTICE: &str = "GhostLink restarted after an unexpected shutdown. Active runs and pending confirmations will be reconciled.";

/// Cloneable trigger that requests cooperative shutdown of daemon tasks.
#[derive(Clone, Debug)]
pub(crate) struct ShutdownHandle {
    tx: Arc<watch::Sender<bool>>,
}

impl ShutdownHandle {
    /// Requests shutdown and wakes every [`ShutdownSignal`] waiter.
    pub(crate) fn trigger(&self) {
        let _ = self.tx.send(true);
    }
}

/// Cloneable cancellation signal for a background or service task.
#[derive(Clone, Debug)]
pub(crate) struct ShutdownSignal {
    rx: watch::Receiver<bool>,
}

impl ShutdownSignal {
    /// Returns whether shutdown has already been requested.
    pub(crate) fn is_requested(&self) -> bool {
        *self.rx.borrow()
    }

    /// Resolves once shutdown is requested; returns immediately if it already
    /// was. The future is cancel-safe and stays pending forever if the sender
    /// is gone without a shutdown request.
    pub(crate) async fn requested(&mut self) {
        if self.is_requested() {
            return;
        }
        loop {
            if self.rx.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
            if self.is_requested() {
                return;
            }
        }
    }
}

/// Creates a linked shutdown handle and signal.
pub(crate) fn shutdown_channel() -> (ShutdownHandle, ShutdownSignal) {
    let (tx, rx) = watch::channel(false);
    (ShutdownHandle { tx: Arc::new(tx) }, ShutdownSignal { rx })
}

/// Waits for SIGTERM or SIGINT (Ctrl-C) on the daemon process.
///
/// Registration failures are logged with static metadata only; if a handler
/// cannot be registered the remaining handler is still awaited.
pub(crate) async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};

        let mut sigterm = match signal(SignalKind::terminate()) {
            Ok(signal) => Some(signal),
            Err(error) => {
                tracing::warn!(
                    error_kind = crate::notify::io_error_kind(&error),
                    "failed to register SIGTERM handler"
                );
                None
            }
        };
        let mut sigint = match signal(SignalKind::interrupt()) {
            Ok(signal) => Some(signal),
            Err(error) => {
                tracing::warn!(
                    error_kind = crate::notify::io_error_kind(&error),
                    "failed to register SIGINT handler"
                );
                None
            }
        };
        match (sigterm.as_mut(), sigint.as_mut()) {
            (Some(term), Some(interrupt)) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = interrupt.recv() => {}
                }
            }
            (Some(term), None) => {
                let _ = term.recv().await;
            }
            (None, Some(interrupt)) => {
                let _ = interrupt.recv().await;
            }
            (None, None) => {
                std::future::pending::<()>().await;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

/// Summary of lifecycle processing at daemon startup.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct StartupStateReport {
    /// Whether the previous run's marker indicated an unclean exit.
    pub(crate) unclean_previous: bool,
    /// Number of allowlisted private-chat recipients considered.
    pub(crate) recipients: usize,
    /// Number of restart notices inserted into the outbox.
    pub(crate) inserted: usize,
    /// Persisted start timestamp for this run (Unix milliseconds).
    pub(crate) started_at_ms: i64,
}

/// Converts allowlisted numeric user IDs into sorted, deduplicated positive
/// private-chat IDs. Non-positive or out-of-range IDs are skipped.
pub(crate) fn allowed_private_chat_ids(allowed_user_ids: &[u64]) -> Vec<i64> {
    let mut ids: Vec<i64> = allowed_user_ids
        .iter()
        .filter_map(|id| i64::try_from(*id).ok())
        .filter(|id| *id > 0)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Records a successful daemon startup and returns a restart-after-crash
/// notice when the previous lifecycle marker indicates an unclean exit.
///
/// Ordering:
/// 1. Read the previous marker and start timestamp; a missing marker (first
///    start) and a clean marker (`1`) never notify.
/// 2. If the previous marker is `0` (running/unclean), enqueue one static
///    outbox notice per allowlisted private chat with a per-incident dedupe key
///    derived from the previous start timestamp. Enqueueing before updating the
///    start marker means a crash in this window retries with the same dedupe
///    keys and cannot duplicate the notice.
/// 3. Persist a strictly newer `last_started_at` and then the running marker
///    (`0`). A crash before this point leaves a clean/absent marker untouched
///    (no false notice) and never runs after `READY=1` without the running
///    marker persisted.
///
/// Returns [`StoreError`] if the store fails. Callers invoke this only after
/// all fallible startup steps (credentials, Telegram setup, client creation)
/// have succeeded, immediately before starting the outbox worker and sending
/// `READY=1`.
pub(crate) fn record_daemon_startup(
    store: &Arc<Mutex<Store>>,
    allowed_user_ids: &[u64],
    now_ms: i64,
) -> Result<StartupStateReport, StoreError> {
    let (previous_marker, previous_started_at) = {
        let store = lock_store(store);
        (
            store.get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)?,
            store.get_runtime_state(RUNTIME_STATE_LAST_STARTED_AT)?,
        )
    };
    let unclean_previous = previous_marker == Some(CLEAN_SHUTDOWN_UNSET);
    let recipients = if unclean_previous {
        allowed_private_chat_ids(allowed_user_ids).len()
    } else {
        0
    };
    let mut inserted = 0usize;
    if unclean_previous && recipients > 0 {
        let incident = previous_started_at
            .map(|value| value.to_string())
            .unwrap_or_else(|| "unknown".to_owned());
        let messages: Vec<NewOutboxMessage> = allowed_private_chat_ids(allowed_user_ids)
            .into_iter()
            .map(|chat_id| {
                NewOutboxMessage::text(chat_id, RESTART_AFTER_CRASH_NOTICE, now_ms)
                    .with_dedupe_key(format!("crash-restart:{incident}:{chat_id}"))
            })
            .collect();
        let results = { lock_store(store).enqueue_outbox_batch(&messages)? };
        inserted = results.iter().filter(|result| result.inserted).count();
    }

    let started_at_ms = match previous_started_at {
        Some(previous) if now_ms <= previous => previous.saturating_add(1),
        _ => now_ms,
    };
    {
        let store = lock_store(store);
        store.set_runtime_state(RUNTIME_STATE_LAST_STARTED_AT, started_at_ms)?;
        if previous_marker != Some(CLEAN_SHUTDOWN_UNSET) {
            store.set_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN, CLEAN_SHUTDOWN_UNSET)?;
        }
    }

    if unclean_previous {
        tracing::warn!(
            recipients,
            inserted,
            "previous daemon run did not shut down cleanly; restart notice processed"
        );
    } else if previous_marker == Some(CLEAN_SHUTDOWN_CLEAN) {
        tracing::info!("daemon startup after clean shutdown");
    } else {
        tracing::info!("daemon first start; lifecycle marker initialized");
    }

    Ok(StartupStateReport {
        unclean_previous,
        recipients,
        inserted,
        started_at_ms,
    })
}

/// Persists the clean-shutdown marker after loops and background tasks have
/// stopped. Leaves `last_started_at` unchanged for diagnostics.
pub(crate) fn mark_clean_shutdown(store: &Arc<Mutex<Store>>) -> Result<(), StoreError> {
    lock_store(store).set_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN, CLEAN_SHUTDOWN_CLEAN)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::os::unix::net::UnixDatagram;
    use std::path::PathBuf;
    use std::time::Duration;

    use ghost_link_store::{OutboxStatus, Store};
    use tempfile::tempdir;

    use super::*;
    use crate::dialogue::Dialogue;
    use crate::notify::{Notifier, NotifyState, NotifyTarget};
    use crate::test_support::{LogCapture, MockOpencode, MockTelegram, drain_outbox};

    const OWNER_ID: u64 = 123_456_789;
    const OTHER_ID: u64 = 987_654_321;
    const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";

    fn new_store() -> Arc<Mutex<Store>> {
        Arc::new(Mutex::new(Store::open_in_memory().expect("open store")))
    }

    async fn new_dialogue(store: Arc<Mutex<Store>>) -> (MockTelegram, MockOpencode, Arc<Dialogue>) {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let dialogue = Arc::new(Dialogue::new(
            Arc::new(telegram.client()),
            Arc::new(opencode.client()),
            store,
            BTreeMap::from([("ghostlink".to_owned(), PathBuf::from(PROJECT_DIR))]),
            300,
        ));
        (telegram, opencode, dialogue)
    }

    #[tokio::test]
    async fn shutdown_signal_resolves_on_trigger_and_immediately_afterwards() {
        let (handle, mut signal) = shutdown_channel();
        assert!(!signal.is_requested());
        handle.trigger();
        tokio::time::timeout(Duration::from_secs(1), signal.requested())
            .await
            .expect("shutdown signal");

        let mut second = signal.clone();
        assert!(second.is_requested());
        tokio::time::timeout(Duration::from_secs(1), second.requested())
            .await
            .expect("already requested signal resolves");
    }

    #[test]
    fn allowed_private_chat_ids_keeps_only_positive_sorted_unique_ids() {
        let ids = allowed_private_chat_ids(&[OTHER_ID, OWNER_ID, OTHER_ID, 0, u64::MAX]);
        assert_eq!(ids, vec![OWNER_ID as i64, OTHER_ID as i64]);
    }

    #[tokio::test]
    async fn first_start_is_silent_and_initializes_markers() {
        let store = new_store();
        let (telegram, _opencode, dialogue) = new_dialogue(Arc::clone(&store)).await;

        let report = record_daemon_startup(&store, &[OWNER_ID], 10_000).expect("first start");
        assert!(!report.unclean_previous);
        assert_eq!(report.recipients, 0);
        assert_eq!(report.inserted, 0);
        assert_eq!(report.started_at_ms, 10_000);
        {
            let guard = lock_store(&store);
            assert_eq!(
                guard
                    .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                    .expect("marker"),
                Some(CLEAN_SHUTDOWN_UNSET)
            );
            assert_eq!(
                guard
                    .get_runtime_state(RUNTIME_STATE_LAST_STARTED_AT)
                    .expect("started"),
                Some(10_000)
            );
            assert!(guard.list_outbox().expect("outbox").is_empty());
        }
        drain_outbox(&dialogue).await;
        assert!(telegram.sent_texts().is_empty());
    }

    #[tokio::test]
    async fn unclean_previous_exit_enqueues_one_notice_per_allowlisted_chat_and_delivers() {
        let store = new_store();
        {
            let guard = lock_store(&store);
            guard
                .set_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN, CLEAN_SHUTDOWN_UNSET)
                .expect("running marker");
            guard
                .set_runtime_state(RUNTIME_STATE_LAST_STARTED_AT, 5_000)
                .expect("previous start");
        }
        let (telegram, _opencode, dialogue) = new_dialogue(Arc::clone(&store)).await;

        let report =
            record_daemon_startup(&store, &[OTHER_ID, OWNER_ID, OWNER_ID, 0, u64::MAX], 10_000)
                .expect("restart");
        assert!(report.unclean_previous);
        assert_eq!(report.recipients, 2);
        assert_eq!(report.inserted, 2);
        assert_eq!(report.started_at_ms, 10_000);

        let items = { lock_store(&store).list_outbox().expect("outbox") };
        assert_eq!(items.len(), 2);
        let mut chats: Vec<i64> = items.iter().map(|item| item.chat_id).collect();
        chats.sort_unstable();
        assert_eq!(chats, vec![OWNER_ID as i64, OTHER_ID as i64]);
        for item in &items {
            assert_eq!(item.status, OutboxStatus::Pending);
            assert_eq!(
                item.payload.as_deref(),
                Some(RESTART_AFTER_CRASH_NOTICE.as_bytes())
            );
            let key = item.dedupe_key.as_deref().expect("dedupe key");
            assert!(key.starts_with("crash-restart:5000:"), "{key}");
            assert!(key.ends_with(&item.chat_id.to_string()), "{key}");
        }
        assert!(
            !RESTART_AFTER_CRASH_NOTICE.contains(&OWNER_ID.to_string()),
            "notice must not include user IDs"
        );
        assert!(!RESTART_AFTER_CRASH_NOTICE.contains("123456789"));

        drain_outbox(&dialogue).await;
        let sent = telegram.sent_texts();
        assert_eq!(sent.len(), 2);
        assert!(
            sent.iter().all(|text| text == RESTART_AFTER_CRASH_NOTICE),
            "{sent:?}"
        );
        let sent_chats: Vec<i64> = telegram
            .successful_sent_messages()
            .iter()
            .filter_map(|body| body.get("chat_id").and_then(serde_json::Value::as_i64))
            .collect();
        assert_eq!(sent_chats.len(), 2);
        assert!(sent_chats.contains(&(OWNER_ID as i64)));
        assert!(sent_chats.contains(&(OTHER_ID as i64)));
    }

    #[tokio::test]
    async fn crash_window_dedupe_prevents_duplicate_restart_notice() {
        let store = new_store();
        {
            let guard = lock_store(&store);
            guard
                .set_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN, CLEAN_SHUTDOWN_UNSET)
                .expect("marker");
            guard
                .set_runtime_state(RUNTIME_STATE_LAST_STARTED_AT, 7_000)
                .expect("start");
        }

        let first = record_daemon_startup(&store, &[OWNER_ID], 10_000).expect("first restart");
        assert_eq!(first.inserted, 1);
        let total_after_first = lock_store(&store).list_outbox().expect("outbox").len();
        assert_eq!(total_after_first, 1);

        // Simulate a crash after the notice was enqueued but before the start
        // marker update was durably applied: the same incident is seen again.
        {
            let guard = lock_store(&store);
            guard
                .set_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN, CLEAN_SHUTDOWN_UNSET)
                .expect("marker reset");
            guard
                .set_runtime_state(RUNTIME_STATE_LAST_STARTED_AT, 7_000)
                .expect("start reset");
        }
        let second = record_daemon_startup(&store, &[OWNER_ID], 10_100).expect("crash retry");
        assert!(second.unclean_previous);
        assert_eq!(second.recipients, 1);
        assert_eq!(second.inserted, 0);
        assert_eq!(lock_store(&store).list_outbox().expect("outbox").len(), 1);
        assert_eq!(second.started_at_ms, 10_100);
    }

    #[tokio::test]
    async fn clean_shutdown_marker_suppresses_next_restart_notice() {
        let store = new_store();
        record_daemon_startup(&store, &[OWNER_ID], 1_000).expect("first start");
        mark_clean_shutdown(&store).expect("clean shutdown");
        assert_eq!(
            lock_store(&store)
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("marker"),
            Some(CLEAN_SHUTDOWN_CLEAN)
        );

        let report = record_daemon_startup(&store, &[OWNER_ID], 2_000).expect("clean restart");
        assert!(!report.unclean_previous);
        assert_eq!(report.inserted, 0);
        assert!(lock_store(&store).list_outbox().expect("outbox").is_empty());
        assert_eq!(
            lock_store(&store)
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("marker"),
            Some(CLEAN_SHUTDOWN_UNSET)
        );
        assert_eq!(report.started_at_ms, 2_000);
    }

    #[tokio::test]
    async fn start_timestamp_is_strictly_increasing_across_same_millisecond_restarts() {
        let store = new_store();
        let first = record_daemon_startup(&store, &[OWNER_ID], 5_000).expect("start");
        assert_eq!(first.started_at_ms, 5_000);
        mark_clean_shutdown(&store).expect("clean");
        let second = record_daemon_startup(&store, &[OWNER_ID], 5_000).expect("restart");
        assert_eq!(second.started_at_ms, 5_001);
        mark_clean_shutdown(&store).expect("clean");
        let third = record_daemon_startup(&store, &[OWNER_ID], 4_000).expect("clock skew");
        assert_eq!(third.started_at_ms, 5_002);
    }

    #[tokio::test]
    async fn startup_logs_contain_only_counts_and_static_status() {
        let store = new_store();
        {
            let guard = lock_store(&store);
            guard
                .set_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN, CLEAN_SHUTDOWN_UNSET)
                .expect("marker");
            guard
                .set_runtime_state(RUNTIME_STATE_LAST_STARTED_AT, 9_000)
                .expect("start");
        }
        let logs = LogCapture::start();
        let report = record_daemon_startup(&store, &[OWNER_ID], 10_000).expect("restart");
        assert_eq!(report.inserted, 1);
        let captured = logs.contents();
        assert!(captured.contains("restart notice processed"), "{captured}");
        assert!(captured.contains("recipients=1"), "{captured}");
        assert!(captured.contains("inserted=1"), "{captured}");
        assert!(!captured.contains(&OWNER_ID.to_string()), "{captured}");
        assert!(!captured.contains(RESTART_AFTER_CRASH_NOTICE), "{captured}");
    }

    #[tokio::test]
    async fn graceful_shutdown_sequence_sends_stopping_and_sets_clean_marker() {
        let store = new_store();
        record_daemon_startup(&store, &[OWNER_ID], 1_000).expect("startup");
        let dir = tempdir().expect("tempdir");
        let socket_path = dir.path().join("notify.sock");
        let receiver = UnixDatagram::bind(&socket_path).expect("bind notify socket");
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("read timeout");
        let target = NotifyTarget::parse(std::ffi::OsStr::new(
            socket_path.to_str().expect("utf8 path"),
        ))
        .expect("parse notify target");
        let notifier = Notifier::with_target(Some(target));

        let (handle, mut signal) = shutdown_channel();
        handle.trigger();
        tokio::time::timeout(Duration::from_secs(1), signal.requested())
            .await
            .expect("shutdown requested");
        notifier.notify(NotifyState::Stopping);
        mark_clean_shutdown(&store).expect("mark clean");

        let mut buffer = [0u8; 64];
        let received = receiver.recv(&mut buffer).expect("receive STOPPING");
        assert_eq!(&buffer[..received], b"STOPPING=1");
        assert_eq!(
            lock_store(&store)
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("marker"),
            Some(CLEAN_SHUTDOWN_CLEAN)
        );

        let next = record_daemon_startup(&store, &[OWNER_ID], 2_000).expect("clean restart");
        assert!(!next.unclean_previous);
        assert_eq!(next.inserted, 0);
        assert!(lock_store(&store).list_outbox().expect("outbox").is_empty());
    }
}
