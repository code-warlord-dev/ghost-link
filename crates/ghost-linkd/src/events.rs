//! OpenCode SSE subscription loop with reconnect backoff, jitter, and
//! reconciliation.
//!
//! The OpenCode event stream at `/api/event` is volatile: it does not replay
//! missed events. On every (re)connect the loop first reconciles active runs
//! through the OpenCode read endpoints (`active_sessions` and
//! `session_messages`) and then processes live terminal execution events.
//! Reconciliation never re-sends the active prompt, so a disconnect or daemon
//! restart cannot replay an uncertain prompt automatically; after finalizing
//! an active run it may dispatch a locally queued follow-up prompt once.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::dialogue::Dialogue;
use crate::lifecycle::ShutdownSignal;

/// Initial reconnect delay used by the daemon before jitter.
pub const INITIAL_RECONNECT_BACKOFF: Duration = Duration::from_secs(1);
/// Maximum reconnect delay used by the daemon.
pub const MAX_RECONNECT_BACKOFF: Duration = Duration::from_secs(30);

/// Bounded exponential backoff with jitter for SSE reconnects.
///
/// The base delay doubles per consecutive failed attempt from `initial` up to
/// `max`. Jitter maps a fraction in `[0, 1]` onto `[base/2, base]`, so delays
/// stay positive, bounded by `max`, and spread reconnects across clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReconnectBackoff {
    initial: Duration,
    max: Duration,
}

impl Default for ReconnectBackoff {
    fn default() -> Self {
        Self::new(INITIAL_RECONNECT_BACKOFF, MAX_RECONNECT_BACKOFF)
    }
}

impl ReconnectBackoff {
    /// Creates a backoff policy. `initial` is the first attempt base delay and
    /// `max` caps all delays.
    pub const fn new(initial: Duration, max: Duration) -> Self {
        Self { initial, max }
    }

    /// Exponential base delay for `attempt` (0-based), capped at `max`.
    pub fn base_delay(&self, attempt: u32) -> Duration {
        let factor = 1u64.checked_shl(attempt.min(62)).unwrap_or(u64::MAX);
        let multiplier = u32::try_from(factor).unwrap_or(u32::MAX);
        self.initial.saturating_mul(multiplier).min(self.max)
    }

    /// Applies deterministic jitter: `base/2 + fraction * base/2`.
    ///
    /// A non-finite fraction is treated as `0.0`; values outside `[0, 1]` are
    /// clamped. The result stays within `[base/2, base]`.
    pub fn delay_with_jitter(&self, attempt: u32, jitter_fraction: f64) -> Duration {
        let base = self.base_delay(attempt);
        let fraction = if jitter_fraction.is_finite() {
            jitter_fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let half_nanos = base.as_nanos() / 2;
        let jitter = (half_nanos as f64 * fraction) as u128;
        let total = half_nanos.saturating_add(jitter.min(half_nanos));
        Duration::from_nanos(u64::try_from(total).unwrap_or(u64::MAX))
    }

    /// Computes the next delay using the current wall-clock subsecond value as
    /// the jitter source.
    pub fn next_delay(&self, attempt: u32) -> Duration {
        self.delay_with_jitter(attempt, jitter_fraction_now())
    }
}

fn jitter_fraction_now() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.subsec_nanos());
    f64::from(nanos) / 1_000_000_000.0
}

/// SSE subscription loop driving [`Dialogue`] event handling and reconciliation.
pub struct EventRuntime {
    dialogue: Arc<Dialogue>,
    backoff: ReconnectBackoff,
}

impl EventRuntime {
    /// Creates a runtime with the production reconnect backoff (1s–30s).
    pub fn new(dialogue: Arc<Dialogue>) -> Self {
        Self::with_backoff(dialogue, ReconnectBackoff::default())
    }

    /// Creates a runtime with an explicit reconnect backoff (used by tests).
    pub fn with_backoff(dialogue: Arc<Dialogue>, backoff: ReconnectBackoff) -> Self {
        Self { dialogue, backoff }
    }

    /// Connects, reconciles, and consumes OpenCode events forever, reconnecting
    /// with bounded exponential backoff and jitter on any failure or EOF.
    #[cfg(test)]
    pub async fn run_loop(&self) {
        self.run_loop_inner(None).await;
    }

    /// Consumes OpenCode events until `shutdown` is requested, cancelling
    /// pending connects, reads, reconciliation, and reconnect backoff promptly.
    pub async fn run_loop_with_shutdown(&self, shutdown: ShutdownSignal) {
        self.run_loop_inner(Some(shutdown)).await;
    }

    async fn run_loop_inner(&self, mut shutdown: Option<ShutdownSignal>) {
        let mut attempt: u32 = 0;
        'outer: loop {
            if shutdown.as_ref().is_some_and(ShutdownSignal::is_requested) {
                break;
            }
            let Some(connected) =
                until_shutdown(&mut shutdown, self.dialogue.opencode().event_stream()).await
            else {
                break;
            };
            match connected {
                Ok(mut stream) => {
                    tracing::info!("OpenCode event stream connected");
                    let Some(reconciled) =
                        until_shutdown(&mut shutdown, self.dialogue.reconcile()).await
                    else {
                        break;
                    };
                    if let Err(error) = reconciled {
                        tracing::warn!(error = %error, "OpenCode reconciliation failed");
                    }
                    let mut saw_event = false;
                    loop {
                        let Some(next) = until_shutdown(&mut shutdown, stream.next_event()).await
                        else {
                            break 'outer;
                        };
                        match next {
                            Ok(Some(event)) => {
                                if !saw_event {
                                    saw_event = true;
                                    attempt = 0;
                                }
                                if let Err(error) = self.dialogue.handle_server_event(&event).await
                                {
                                    tracing::warn!(
                                        kind = %event.kind,
                                        error = %error,
                                        "failed to handle OpenCode event"
                                    );
                                }
                            }
                            Ok(None) => {
                                tracing::warn!("OpenCode event stream ended");
                                break;
                            }
                            Err(error) => {
                                tracing::warn!(error = %error, "OpenCode event stream error");
                                break;
                            }
                        }
                    }
                }
                Err(error) => {
                    tracing::warn!(error = %error, "OpenCode event stream connection failed");
                }
            }
            let delay = self.backoff.next_delay(attempt);
            attempt = attempt.saturating_add(1);
            tracing::info!(
                backoff_ms = u64::try_from(delay.as_millis()).unwrap_or(u64::MAX),
                "waiting to reconnect OpenCode event stream"
            );
            let Some(()) = until_shutdown(&mut shutdown, tokio::time::sleep(delay)).await else {
                break;
            };
        }
    }
}

async fn until_shutdown<T, F>(shutdown: &mut Option<ShutdownSignal>, future: F) -> Option<T>
where
    F: std::future::Future<Output = T>,
{
    match shutdown.as_mut() {
        Some(signal) => tokio::select! {
            output = future => Some(output),
            () = signal.requested() => None,
        },
        None => Some(future.await),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use ghost_link_core::{
        AcceptedUpdate, Admission, ChatKind, MessageUpdate, RunStatus, admit_update,
    };
    use ghost_link_store::Store;
    use serde_json::{Value, json};
    use tokio::task::JoinHandle;

    use super::*;
    use crate::dialogue::lock_store;
    use crate::outbox::{OutboxWorker, OutboxWorkerHandle};
    use crate::test_support::{
        MockOpencode, MockTelegram, success_messages_for_prompt, unix_now_secs, wait_for,
    };

    const OWNER_ID: u64 = 123_456_789;
    const CHAT_ID: i64 = 123_456_789;
    const MESSAGE_DATE: i64 = 1_767_000_000;
    const PROJECT_DIR: &str = "/tmp/ghostlink-test-project";
    const FINAL_ANSWER: &str = "MOCK_TEXT: hello from mock";

    struct EventRig {
        telegram: MockTelegram,
        opencode: MockOpencode,
        store: Arc<Mutex<Store>>,
        dialogue: Arc<Dialogue>,
        _outbox: OutboxWorkerHandle,
    }

    impl EventRig {
        async fn new() -> Self {
            let telegram = MockTelegram::start().await;
            let opencode = MockOpencode::start().await;
            let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
            let dialogue = Arc::new(Dialogue::new(
                Arc::new(telegram.client()),
                Arc::new(opencode.client()),
                Arc::clone(&store),
                BTreeMap::from([("ghostlink".to_owned(), PathBuf::from(PROJECT_DIR))]),
                300,
            ));
            let outbox = Arc::new(OutboxWorker::new(Arc::clone(&dialogue))).start();
            Self {
                telegram,
                opencode,
                store,
                dialogue,
                _outbox: outbox,
            }
        }

        async fn send_prompt(&self, text: &str) {
            let update = MessageUpdate {
                attachment: None,
                update_id: 1,
                message_id: None,
                media_group_id: None,
                from_id: Some(OWNER_ID),
                chat_id: CHAT_ID,
                chat_kind: ChatKind::Private,
                text: Some(text.to_owned()),
                message_date: unix_now_secs(),
            };
            let accepted: AcceptedUpdate = match admit_update(&update, &[OWNER_ID]) {
                Admission::Accepted(accepted) => accepted,
                Admission::Rejected(reason) => panic!("update must be admitted: {reason}"),
            };
            self.dialogue
                .handle_update(&accepted)
                .await
                .expect("handle prompt");
        }

        fn session_id(&self) -> String {
            lock_store(&self.store)
                .get_session(CHAT_ID)
                .expect("get session")
                .expect("session exists")
        }

        fn run_status(&self, run_id: i64) -> RunStatus {
            lock_store(&self.store)
                .get_run(run_id)
                .expect("get run")
                .expect("run exists")
                .status
        }

        fn active_runs_len(&self) -> usize {
            lock_store(&self.store)
                .active_runs()
                .expect("active runs")
                .len()
        }

        fn start_runtime(&self, initial: Duration, max: Duration) -> JoinHandle<()> {
            let runtime = EventRuntime::with_backoff(
                Arc::clone(&self.dialogue),
                ReconnectBackoff::new(initial, max),
            );
            tokio::spawn(async move { runtime.run_loop().await })
        }

        fn messages_requests(&self, session_id: &str) -> usize {
            let target = format!("/api/session/{session_id}/message");
            self.opencode
                .requests_matching("GET", |path| path == target)
                .len()
        }
    }

    fn event(kind: &str, data: Value) -> Value {
        json!({
            "id": "evt_test_001",
            "type": kind,
            "data": data
        })
    }

    fn success_event(session_id: &str) -> Value {
        event(
            "session.execution.succeeded",
            json!({ "sessionID": session_id }),
        )
    }

    #[test]
    fn reconnect_backoff_is_bounded_exponential_and_jittered() {
        assert_eq!(INITIAL_RECONNECT_BACKOFF, Duration::from_secs(1));
        assert_eq!(MAX_RECONNECT_BACKOFF, Duration::from_secs(30));
        let policy = ReconnectBackoff::new(Duration::from_secs(1), Duration::from_secs(30));

        let expected = [
            (0, Duration::from_secs(1)),
            (1, Duration::from_secs(2)),
            (2, Duration::from_secs(4)),
            (3, Duration::from_secs(8)),
            (4, Duration::from_secs(16)),
            (5, Duration::from_secs(30)),
            (6, Duration::from_secs(30)),
            (32, Duration::from_secs(30)),
            (u32::MAX, Duration::from_secs(30)),
        ];
        for (attempt, delay) in expected {
            assert_eq!(policy.base_delay(attempt), delay, "attempt {attempt}");
        }
        assert_eq!(ReconnectBackoff::default(), policy);

        for attempt in [0, 1, 4, 5, 10] {
            let base = policy.base_delay(attempt);
            let half = base / 2;
            assert_eq!(policy.delay_with_jitter(attempt, 0.0), half);
            assert_eq!(policy.delay_with_jitter(attempt, 1.0), base);
            let mid = policy.delay_with_jitter(attempt, 0.5);
            assert!(mid >= half && mid <= base, "attempt {attempt}: {mid:?}");
            assert_eq!(policy.delay_with_jitter(attempt, -1.0), half);
            assert_eq!(policy.delay_with_jitter(attempt, 2.0), base);
            assert_eq!(policy.delay_with_jitter(attempt, f64::NAN), half);
            let next = policy.next_delay(attempt);
            assert!(next >= half && next <= base, "attempt {attempt}: {next:?}");
            assert!(next <= MAX_RECONNECT_BACKOFF);
        }
    }

    #[tokio::test]
    async fn event_stream_delivers_answer_ignores_unknown_and_duplicate_events_and_never_reprompts()
    {
        let rig = EventRig::new().await;
        rig.send_prompt("hello").await;
        let session_id = rig.session_id();
        let prompt_id = rig
            .store
            .lock()
            .expect("store lock")
            .get_run(1)
            .expect("get run")
            .expect("run exists")
            .prompt_message_id
            .expect("prompt id");
        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&prompt_id));
        rig.opencode.set_active_sessions(&[session_id.as_str()]);

        rig.opencode.push_sse_events(&[
            event("server.connected", json!({ "stream": "fake" })),
            event(
                "session.something.unknown",
                json!({ "sessionID": session_id }),
            ),
            success_event(&session_id),
        ]);
        rig.opencode.push_sse_events(&[
            event("server.connected", json!({ "stream": "fake" })),
            success_event(&session_id),
        ]);

        let task = rig.start_runtime(Duration::from_millis(10), Duration::from_millis(40));
        wait_for(Duration::from_secs(2), || {
            rig.telegram.sent_non_marker_texts() == vec![FINAL_ANSWER.to_owned()]
                && rig.run_status(1) == RunStatus::Done
        })
        .await;
        assert_eq!(rig.run_status(1), RunStatus::Done);
        assert_eq!(rig.active_runs_len(), 0);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);

        // Wait until the duplicate SSE connection has been consumed and a
        // later reconnect has at least been attempted; nothing may resend.
        wait_for(Duration::from_secs(2), || {
            rig.opencode.event_stream_requests().len() >= 3
        })
        .await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(
            rig.telegram.sent_non_marker_texts(),
            vec![FINAL_ANSWER.to_owned()]
        );
        assert_eq!(rig.messages_requests(&session_id), 1);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);

        let stream_requests = rig.opencode.event_stream_requests();
        assert_eq!(stream_requests[0].target, "/api/event");
        assert!(
            stream_requests[0]
                .header("authorization")
                .is_some_and(|value| value.starts_with("Basic "))
        );
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn sse_disconnect_and_reconnect_reconciles_and_delivers_pending_answer_once() {
        let rig = EventRig::new().await;
        rig.send_prompt("slow work").await;
        let session_id = rig.session_id();
        let prompt_id = rig
            .store
            .lock()
            .expect("store lock")
            .get_run(1)
            .expect("get run")
            .expect("run exists")
            .prompt_message_id
            .expect("prompt id");
        assert_eq!(rig.opencode.prompt_requests().len(), 1);

        // First SSE connection sees the run still active in the backend and
        // disconnects before the completion event is emitted.
        rig.opencode.set_active_sessions(&[session_id.as_str()]);
        rig.opencode
            .push_sse_events(&[event("server.connected", json!({ "stream": "fake" }))]);
        rig.opencode
            .push_sse_events(&[event("server.connected", json!({ "stream": "fake" }))]);
        let task = rig.start_runtime(Duration::from_millis(400), Duration::from_millis(800));
        // Wait until the first connection's reconcile has queried the active
        // sessions. The mock snapshots the active list while handling that
        // request, so observing it guarantees the first reconcile saw the
        // still-running session even if the backend state is updated below
        // before the response reaches the runtime.
        wait_for(Duration::from_secs(2), || {
            !rig.opencode
                .requests_matching("GET", |path| path == "/api/session/active")
                .is_empty()
        })
        .await;

        // By the time the reconnect happens the backend run has finished;
        // reconciliation must fetch the messages and deliver the pending
        // answer without reprompt.
        rig.opencode.set_active_sessions(&[]);
        rig.opencode
            .set_messages(&session_id, success_messages_for_prompt(&prompt_id));

        wait_for(Duration::from_secs(3), || {
            rig.telegram.sent_non_marker_texts() == vec![FINAL_ANSWER.to_owned()]
                && rig.run_status(1) == RunStatus::Done
        })
        .await;
        task.abort();
        let _ = task.await;

        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.opencode.event_stream_requests().len(), 2);
        assert_eq!(rig.messages_requests(&session_id), 1);
        assert_eq!(rig.run_status(1), RunStatus::Done);
        assert_eq!(rig.active_runs_len(), 0);
        let active_requests = rig
            .opencode
            .requests_matching("GET", |path| path == "/api/session/active");
        assert!(active_requests.len() >= 2);
    }

    #[tokio::test]
    async fn restart_like_reconcile_on_connect_finalizes_existing_run_without_prompt() {
        let rig = EventRig::new().await;
        {
            let store = lock_store(&rig.store);
            store
                .set_session(CHAT_ID, "ses_restarted")
                .expect("set session");
            store
                .create_run(
                    CHAT_ID,
                    "ses_restarted",
                    Some("msg_before_crash"),
                    MESSAGE_DATE,
                )
                .expect("create existing run");
        }
        rig.opencode.set_active_sessions(&[]);
        rig.opencode.set_messages(
            "ses_restarted",
            success_messages_for_prompt("msg_before_crash"),
        );
        rig.opencode
            .push_sse_events(&[event("server.connected", json!({ "stream": "fake" }))]);

        let task = rig.start_runtime(Duration::from_millis(10), Duration::from_millis(40));
        wait_for(Duration::from_secs(2), || {
            rig.telegram.sent_non_marker_texts() == vec![FINAL_ANSWER.to_owned()]
                && rig.run_status(1) == RunStatus::Done
        })
        .await;

        assert!(
            rig.opencode.prompt_requests().is_empty(),
            "reconciliation must never call prompt"
        );
        assert!(rig.opencode.session_create_requests().is_empty());
        assert_eq!(rig.run_status(1), RunStatus::Done);
        assert_eq!(rig.active_runs_len(), 0);
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn sse_connect_and_reconnect_reconcile_pending_permissions_and_forms() {
        let rig = EventRig::new().await;
        rig.send_prompt("hello").await;
        let session_id = rig.session_id();
        rig.opencode.set_active_sessions(&[session_id.as_str()]);
        rig.opencode.set_pending_permissions(
            &session_id,
            &[json!({
                "id": "per_sse_reconcile",
                "sessionID": session_id,
                "action": "shell",
                "resources": ["echo sse reconcile"],
                "save": ["echo *"]
            })],
        );
        rig.opencode.set_pending_forms(
            &session_id,
            &[json!({
                "id": "frm_sse_reconcile",
                "sessionID": session_id,
                "title": "SSE reconcile form",
                "fields": [{
                    "key": "q0",
                    "title": "Pick",
                    "type": "string",
                    "options": [{ "value": "Alpha", "label": "Alpha" }],
                    "custom": false
                }]
            })],
        );
        rig.opencode
            .push_sse_events(&[event("server.connected", json!({ "stream": "fake" }))]);
        rig.opencode
            .push_sse_events(&[event("server.connected", json!({ "stream": "fake" }))]);

        let task = rig.start_runtime(Duration::from_millis(10), Duration::from_millis(40));
        wait_for(Duration::from_secs(2), || {
            rig.telegram.keyboard_messages().len() == 2
                && rig.opencode.event_stream_requests().len() >= 2
        })
        .await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(rig.telegram.keyboard_messages().len(), 2);
        assert_eq!(rig.opencode.permission_reply_requests().len(), 0);
        assert_eq!(rig.opencode.form_reply_requests().len(), 0);
        assert_eq!(rig.opencode.form_cancel_requests().len(), 0);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn sse_handle_reports_failure_and_stream_reconnects() {
        let rig = EventRig::new().await;
        rig.send_prompt("fail me").await;
        let session_id = rig.session_id();
        rig.opencode.set_active_sessions(&[session_id.as_str()]);
        rig.opencode.push_sse_events(&[event(
            "session.execution.failed",
            json!({ "sessionID": session_id }),
        )]);

        let task = rig.start_runtime(Duration::from_millis(10), Duration::from_millis(40));
        wait_for(Duration::from_secs(2), || {
            rig.telegram.sent_non_marker_texts()
                == vec![crate::dialogue::RUN_FAILED_NOTICE.to_owned()]
        })
        .await;
        assert_eq!(rig.run_status(1), RunStatus::Failed);
        assert_eq!(rig.active_runs_len(), 0);
        wait_for(Duration::from_secs(2), || {
            rig.opencode.event_stream_requests().len() >= 2
        })
        .await;
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn native_stop_then_sse_interrupted_event_delivers_aborted_notice() {
        let rig = EventRig::new().await;
        rig.send_prompt("slow work").await;
        let session_id = rig.session_id();
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.run_status(1), RunStatus::Running);

        rig.dialogue
            .handle_stopped_generation(CHAT_ID, 1)
            .await
            .expect("native stop");
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        assert!(rig.telegram.sent_non_marker_texts().is_empty());

        rig.opencode.set_active_sessions(&[session_id.as_str()]);
        rig.opencode.push_sse_events(&[event(
            "session.execution.interrupted",
            json!({ "sessionID": session_id }),
        )]);
        let task = rig.start_runtime(Duration::from_millis(10), Duration::from_millis(40));
        wait_for(Duration::from_secs(2), || {
            rig.run_status(1) == RunStatus::Aborted
                && rig.telegram.sent_non_marker_texts()
                    == vec![crate::dialogue::RUN_ABORTED_NOTICE.to_owned()]
        })
        .await;
        assert_eq!(rig.active_runs_len(), 0);
        assert_eq!(rig.opencode.prompt_requests().len(), 1);
        assert_eq!(rig.opencode.interrupt_requests().len(), 1);
        task.abort();
        let _ = task.await;
    }

    #[tokio::test]
    async fn event_loop_with_shutdown_cancels_reconnect_backoff_promptly() {
        let rig = EventRig::new().await;
        let runtime = EventRuntime::with_backoff(
            Arc::clone(&rig.dialogue),
            ReconnectBackoff::new(Duration::from_secs(60), Duration::from_secs(60)),
        );
        let (handle, signal) = crate::lifecycle::shutdown_channel();
        let task = tokio::spawn(async move {
            runtime.run_loop_with_shutdown(signal).await;
        });
        wait_for(Duration::from_secs(2), || {
            !rig.opencode.event_stream_requests().is_empty()
        })
        .await;
        handle.trigger();
        tokio::time::timeout(Duration::from_secs(1), task)
            .await
            .expect("event loop stops on shutdown")
            .expect("join event loop");
        let requests = rig.opencode.event_stream_requests().len();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(rig.opencode.event_stream_requests().len(), requests);
    }
}
