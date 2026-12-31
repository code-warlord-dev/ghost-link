//! Durable Telegram outbox worker and delivery policy.
//!
//! Informational replies, notices, and final agent answers are persisted in
//! SQLite (schema v7) and delivered by one background worker in strict global
//! FIFO order by outbox row ID. The worker never holds the store mutex across a
//! network await. Telegram HTTP 429 `retry_after` values are honored exactly;
//! network errors, timeouts, and 5xx responses use bounded exponential backoff
//! with jitter. HTML parse rejections fall back to plain text and long response
//! document rejections fall back to chunked delivery.
//!
//! Streaming drafts, callback-query answers, and action-bearing keyboards are
//! intentionally not part of the outbox; those interactive paths stay direct
//! and fail-closed in [`crate::dialogue`].

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ghost_link_store::{NewOutboxMessage, OutboxItem, OutboxKind, OutboxPurpose, StoreError};
use ghost_link_tg::TelegramError;
use tokio::sync::Notify;
use tokio::task::JoinHandle;

use crate::dialogue::{
    Dialogue, FORMATTED_PARSE_MODE, RESPONSE_DOCUMENT_CAPTION, RESPONSE_DOCUMENT_FILENAME,
    RuntimeError, is_html_parse_rejection, lock_store, split_message,
};
use crate::format::{
    DOCUMENT_THRESHOLD_UTF16_UNITS, TELEGRAM_SAFE_MESSAGE_UTF16_UNITS, markdown_to_telegram_html,
    split_for_telegram, utf16_len,
};

/// Initial outbox retry delay after network/5xx failures, in milliseconds.
pub const DEFAULT_OUTBOX_BASE_BACKOFF_MS: u64 = 1_000;
/// Maximum outbox retry delay after repeated failures, in milliseconds (5 min).
pub const DEFAULT_OUTBOX_MAX_BACKOFF_MS: u64 = 300_000;

/// Wakes the outbox worker when a new row is enqueued.
#[derive(Debug, Default)]
pub(crate) struct OutboxWake {
    notify: Notify,
}

impl OutboxWake {
    /// Creates a wake handle.
    pub(crate) fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    /// Signals the worker that new work may be available.
    pub(crate) fn notify(&self) {
        self.notify.notify_one();
    }

    /// Waits for a wake signal.
    pub(crate) async fn notified(&self) {
        self.notify.notified().await;
    }
}

/// Bounded exponential backoff with deterministic/injectable jitter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct OutboxBackoff {
    base_ms: u64,
    max_ms: u64,
}

impl Default for OutboxBackoff {
    fn default() -> Self {
        Self::new(
            DEFAULT_OUTBOX_BASE_BACKOFF_MS,
            DEFAULT_OUTBOX_MAX_BACKOFF_MS,
        )
    }
}

impl OutboxBackoff {
    /// Creates a backoff policy; `max_ms` is normalized to at least `base_ms`.
    pub(crate) fn new(base_ms: u64, max_ms: u64) -> Self {
        let max_ms = max_ms.max(base_ms);
        Self { base_ms, max_ms }
    }

    /// Returns the unjittered delay for a claimed item's attempt count.
    pub(crate) fn base_delay_ms(&self, attempts: u32) -> u64 {
        let exponent = attempts.saturating_sub(1).min(62);
        let factor = 1u64.checked_shl(exponent).unwrap_or(u64::MAX);
        self.base_ms.saturating_mul(factor).min(self.max_ms)
    }

    /// Applies jitter in `[base/2, base]` using a fraction in `[0, 1]`.
    ///
    /// Non-finite fractions are treated as `0.0`; out-of-range values are
    /// clamped. The result never exceeds `max_ms`.
    pub(crate) fn delay_ms(&self, attempts: u32, jitter_fraction: f64) -> u64 {
        let base = self.base_delay_ms(attempts);
        let fraction = if jitter_fraction.is_finite() {
            jitter_fraction.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let low = base / 2;
        let span = base.saturating_sub(low);
        let jitter = (span as f64 * fraction) as u64;
        low.saturating_add(jitter).min(base).min(self.max_ms)
    }
}

/// Summary of one manual or background outbox processing pass.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct OutboxProcessReport {
    /// Rows claimed for a delivery attempt.
    pub claimed: usize,
    /// Rows accepted by Telegram.
    pub delivered: usize,
    /// Rows rescheduled for retry (including HTML plain fallback conversion).
    pub retried: usize,
    /// Rows permanently failed.
    pub failed: usize,
    /// Documents superseded by chunked fallback rows.
    pub superseded: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RetrySchedule {
    error_kind: &'static str,
    error_code: Option<i64>,
    retry_after_secs: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FailureClass {
    Retryable(RetrySchedule),
    HtmlParseRejected {
        error_code: Option<i64>,
    },
    Permanent {
        error_kind: &'static str,
        error_code: Option<i64>,
    },
}

/// Single background outbox delivery worker.
pub(crate) struct OutboxWorker {
    dialogue: Arc<Dialogue>,
    backoff: OutboxBackoff,
    fixed_jitter: Option<f64>,
}

impl OutboxWorker {
    /// Creates a worker with production backoff (1s initial, 5min cap).
    pub(crate) fn new(dialogue: Arc<Dialogue>) -> Self {
        Self {
            dialogue,
            backoff: OutboxBackoff::default(),
            fixed_jitter: None,
        }
    }

    /// Overrides backoff for tests.
    #[cfg(test)]
    pub(crate) fn with_backoff(mut self, backoff: OutboxBackoff) -> Self {
        self.backoff = backoff;
        self
    }

    /// Fixes the jitter fraction for deterministic retry scheduling in tests.
    #[cfg(test)]
    pub(crate) fn with_fixed_jitter(mut self, fraction: f64) -> Self {
        self.fixed_jitter = Some(fraction);
        self
    }

    fn jitter_fraction(&self) -> f64 {
        self.fixed_jitter.unwrap_or_else(now_jitter_fraction)
    }

    /// Processes every currently due outbox item at `now_ms`, stopping when
    /// the queue is empty or the earliest pending item is scheduled later.
    ///
    /// This is synchronous with respect to the caller and is useful both for
    /// deterministic tests and inside the background loop.
    pub(crate) async fn process_due_at(
        &self,
        now_ms: i64,
    ) -> Result<OutboxProcessReport, RuntimeError> {
        let mut report = OutboxProcessReport::default();
        loop {
            let claimed = {
                let store = lock_store(self.dialogue.store());
                store.claim_next_outbox_due(now_ms)?
            };
            let Some(item) = claimed else {
                break;
            };
            report.claimed += 1;
            match self.process_claimed(&item, now_ms).await? {
                AttemptOutcome::Delivered => report.delivered += 1,
                AttemptOutcome::Retried => report.retried += 1,
                AttemptOutcome::Failed => report.failed += 1,
                AttemptOutcome::Superseded => report.superseded += 1,
            }
        }
        Ok(report)
    }

    async fn process_claimed(
        &self,
        item: &OutboxItem,
        now_ms: i64,
    ) -> Result<AttemptOutcome, RuntimeError> {
        let Some(payload) = item.payload.clone() else {
            self.fail_item(item, "missing_payload", now_ms).await?;
            return Ok(AttemptOutcome::Failed);
        };
        let send_result = match item.kind {
            OutboxKind::Text => {
                let Ok(text) = std::str::from_utf8(&payload) else {
                    self.fail_item(item, "invalid_payload_utf8", now_ms).await?;
                    return Ok(AttemptOutcome::Failed);
                };
                self.dialogue
                    .telegram()
                    .send_message(item.chat_id, text)
                    .await
            }
            OutboxKind::Html => {
                let Ok(html) = std::str::from_utf8(&payload) else {
                    self.fail_item(item, "invalid_payload_utf8", now_ms).await?;
                    return Ok(AttemptOutcome::Failed);
                };
                let parse_mode = item.parse_mode.as_deref().unwrap_or(FORMATTED_PARSE_MODE);
                self.dialogue
                    .telegram()
                    .send_formatted_message(item.chat_id, html, parse_mode)
                    .await
            }
            OutboxKind::Document => {
                let Some(filename) = item.filename.as_deref() else {
                    self.fail_item(item, "missing_filename", now_ms).await?;
                    return Ok(AttemptOutcome::Failed);
                };
                self.dialogue
                    .telegram()
                    .send_document(
                        item.chat_id,
                        filename,
                        &payload,
                        item.caption.as_deref(),
                        item.parse_mode.as_deref(),
                    )
                    .await
            }
        };

        let Err(error) = send_result else {
            {
                let store = lock_store(self.dialogue.store());
                if !store.mark_outbox_done(item.id, None, now_ms)? {
                    return Err(RuntimeError::Store(StoreError::InvalidData(
                        "outbox item changed while sending",
                    )));
                }
            }
            tracing::info!(
                outbox_id = item.id,
                chat_id = item.chat_id,
                kind = item.kind.as_str(),
                purpose = item.purpose.as_str(),
                attempts = item.attempts,
                "outbox item delivered"
            );
            self.notify_run(item).await?;
            return Ok(AttemptOutcome::Delivered);
        };

        let failure = classify_failure(&error, item.kind);

        if matches!(failure, FailureClass::HtmlParseRejected { .. }) {
            let converted = {
                let store = lock_store(self.dialogue.store());
                store.fallback_outbox_html_to_plain(item.id, now_ms)?
            };
            if converted {
                tracing::warn!(
                    outbox_id = item.id,
                    chat_id = item.chat_id,
                    attempts = item.attempts,
                    error_code = 400,
                    "HTML outbox chunk rejected; converted to plain text fallback"
                );
                return Ok(AttemptOutcome::Retried);
            }
            self.fail_item(item, "html_fallback_missing", now_ms)
                .await?;
            return Ok(AttemptOutcome::Failed);
        }

        match failure {
            FailureClass::Retryable(schedule) => {
                let delay_ms = retry_delay_ms(
                    self.backoff,
                    item.attempts,
                    schedule,
                    self.jitter_fraction(),
                );
                let next_attempt_at = add_millis(now_ms, delay_ms);
                {
                    let store = lock_store(self.dialogue.store());
                    if !store.reschedule_outbox_retry(
                        item.id,
                        next_attempt_at,
                        now_ms,
                        schedule.error_kind,
                    )? {
                        return Err(RuntimeError::Store(StoreError::InvalidData(
                            "outbox item changed while rescheduling",
                        )));
                    }
                }
                tracing::warn!(
                    outbox_id = item.id,
                    chat_id = item.chat_id,
                    kind = item.kind.as_str(),
                    attempts = item.attempts,
                    error_kind = schedule.error_kind,
                    error_code = schedule.error_code,
                    retry_after_secs = schedule.retry_after_secs,
                    delay_ms,
                    next_attempt_at,
                    "transient outbox delivery failure; retry scheduled"
                );
                Ok(AttemptOutcome::Retried)
            }
            FailureClass::Permanent {
                error_kind,
                error_code,
            } => {
                if item.kind == OutboxKind::Document
                    && item.purpose == OutboxPurpose::FinalAnswer
                    && let (Some(run_id), Some(fallback)) =
                        (item.run_id, item.fallback_payload.as_deref())
                {
                    let Ok(text) = std::str::from_utf8(fallback) else {
                        self.fail_item(item, "invalid_payload_utf8", now_ms).await?;
                        return Ok(AttemptOutcome::Failed);
                    };
                    let chunks =
                        build_final_answer_chunk_messages(run_id, item.chat_id, text, now_ms);
                    let replaced = {
                        let store = lock_store(self.dialogue.store());
                        store.supersede_outbox_document(item.id, &chunks, now_ms)?
                    };
                    if replaced.is_some() {
                        tracing::warn!(
                            outbox_id = item.id,
                            chat_id = item.chat_id,
                            attempts = item.attempts,
                            error_kind,
                            error_code,
                            fallback_chunks = chunks.len(),
                            "document outbox delivery rejected; falling back to chunked text"
                        );
                        self.notify_run(item).await?;
                        return Ok(AttemptOutcome::Superseded);
                    }
                }
                self.fail_item_with(item, error_kind, error_code, now_ms)
                    .await?;
                Ok(AttemptOutcome::Failed)
            }
            FailureClass::HtmlParseRejected { .. } => unreachable!("handled above"),
        }
    }

    async fn fail_item(
        &self,
        item: &OutboxItem,
        error_kind: &'static str,
        now_ms: i64,
    ) -> Result<(), RuntimeError> {
        self.fail_item_with(item, error_kind, None, now_ms).await
    }

    async fn fail_item_with(
        &self,
        item: &OutboxItem,
        error_kind: &'static str,
        error_code: Option<i64>,
        now_ms: i64,
    ) -> Result<(), RuntimeError> {
        {
            let store = lock_store(self.dialogue.store());
            if !store.mark_outbox_failed(item.id, error_kind, now_ms)? {
                return Err(RuntimeError::Store(StoreError::InvalidData(
                    "outbox item changed while failing",
                )));
            }
        }
        tracing::warn!(
            outbox_id = item.id,
            chat_id = item.chat_id,
            kind = item.kind.as_str(),
            purpose = item.purpose.as_str(),
            attempts = item.attempts,
            error_kind,
            error_code,
            "outbox item permanently failed"
        );
        self.notify_run(item).await?;
        Ok(())
    }

    async fn notify_run(&self, item: &OutboxItem) -> Result<(), RuntimeError> {
        if matches!(
            item.purpose,
            OutboxPurpose::FinalAnswer | OutboxPurpose::RunNotice
        ) && let Some(run_id) = item.run_id
        {
            self.dialogue.on_outbox_item_finished(run_id).await?;
        }
        Ok(())
    }

    /// Spawns the background loop and returns a handle that aborts on drop or
    /// shuts down cleanly via [`OutboxWorkerHandle::shutdown`].
    pub(crate) fn start(self: Arc<Self>) -> OutboxWorkerHandle {
        let shutdown = Arc::new(OutboxShutdown::default());
        let task_shutdown = Arc::clone(&shutdown);
        let task = tokio::spawn(async move {
            self.run_loop(task_shutdown).await;
        });
        OutboxWorkerHandle {
            shutdown,
            task: Some(task),
        }
    }

    async fn run_loop(self: Arc<Self>, shutdown: Arc<OutboxShutdown>) {
        let started_at = unix_ms_now();
        let recovered = {
            let store = lock_store(self.dialogue.store());
            store.reset_sending_outbox(started_at)
        };
        match recovered {
            Ok(recovered) if recovered > 0 => {
                tracing::warn!(
                    recovered,
                    "outbox worker recovered interrupted sending items"
                );
            }
            Ok(_) => {}
            Err(error) => {
                tracing::warn!(error = %error, "failed to recover interrupted outbox items");
            }
        }
        tracing::info!("outbox worker started");
        let mut store_backoff = Duration::from_secs(1);
        loop {
            if shutdown.is_stopped() {
                break;
            }
            let now_ms = unix_ms_now();
            match self.process_due_at(now_ms).await {
                Ok(report) => {
                    if report.claimed > 0 {
                        store_backoff = Duration::from_secs(1);
                        tracing::debug!(
                            claimed = report.claimed,
                            delivered = report.delivered,
                            retried = report.retried,
                            failed = report.failed,
                            superseded = report.superseded,
                            "outbox processing pass completed"
                        );
                        continue;
                    }
                }
                Err(error) => {
                    tracing::warn!(error = %error, "outbox processing pass failed");
                    if let Err(recovery_error) = {
                        let store = lock_store(self.dialogue.store());
                        store.reset_sending_outbox(unix_ms_now())
                    } {
                        tracing::warn!(
                            error = %recovery_error,
                            "failed to reset outbox item after processing error"
                        );
                    }
                    tokio::select! {
                        () = shutdown.notified() => break,
                        () = tokio::time::sleep(store_backoff) => {}
                    }
                    store_backoff = store_backoff.saturating_mul(2).min(Duration::from_secs(30));
                    continue;
                }
            }

            let next_due = {
                let store = lock_store(self.dialogue.store());
                store.next_pending_outbox_due_at()
            };
            match next_due {
                Ok(Some(at)) => {
                    let now_ms = unix_ms_now();
                    if at > now_ms {
                        let delay_ms = u64::try_from(at.saturating_sub(now_ms)).unwrap_or(u64::MAX);
                        tokio::select! {
                            () = shutdown.notified() => break,
                            () = self.dialogue.outbox_wake().notified() => {}
                            () = tokio::time::sleep(Duration::from_millis(delay_ms)) => {}
                        }
                    } else {
                        tokio::task::yield_now().await;
                    }
                }
                Ok(None) => {
                    tokio::select! {
                        () = shutdown.notified() => break,
                        () = self.dialogue.outbox_wake().notified() => {}
                    }
                }
                Err(error) => {
                    tracing::warn!(error = %error, "failed to inspect outbox retry schedule");
                    tokio::select! {
                        () = shutdown.notified() => break,
                        () = tokio::time::sleep(store_backoff) => {}
                    }
                    store_backoff = store_backoff.saturating_mul(2).min(Duration::from_secs(30));
                }
            }
        }
        tracing::info!("outbox worker stopped");
    }
}

enum AttemptOutcome {
    Delivered,
    Retried,
    Failed,
    Superseded,
}

/// Shutdown signal for the background outbox worker.
#[derive(Debug, Default)]
pub(crate) struct OutboxShutdown {
    stopped: AtomicBool,
    notify: Notify,
}

impl OutboxShutdown {
    /// Requests shutdown and wakes the worker.
    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::SeqCst);
        self.notify.notify_one();
    }

    fn is_stopped(&self) -> bool {
        self.stopped.load(Ordering::SeqCst)
    }

    async fn notified(&self) {
        self.notify.notified().await;
    }
}

/// Handle for a background outbox worker task.
pub(crate) struct OutboxWorkerHandle {
    shutdown: Arc<OutboxShutdown>,
    task: Option<JoinHandle<()>>,
}

impl OutboxWorkerHandle {
    /// Signals shutdown and waits for the background task to exit.
    pub(crate) async fn shutdown(mut self) {
        self.shutdown.stop();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for OutboxWorkerHandle {
    fn drop(&mut self) {
        self.shutdown.stop();
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

fn classify_failure(error: &TelegramError, kind: OutboxKind) -> FailureClass {
    if kind == OutboxKind::Html && is_html_parse_rejection(error) {
        return FailureClass::HtmlParseRejected {
            error_code: api_error_code(error),
        };
    }
    match error {
        TelegramError::Request(_) => FailureClass::Retryable(RetrySchedule {
            error_kind: "network_error",
            error_code: None,
            retry_after_secs: None,
        }),
        TelegramError::Api {
            error_code,
            retry_after,
            ..
        } if *error_code == 429 => FailureClass::Retryable(RetrySchedule {
            error_kind: "rate_limited",
            error_code: Some(*error_code),
            retry_after_secs: *retry_after,
        }),
        TelegramError::Api { error_code, .. } if (500..=599).contains(error_code) => {
            FailureClass::Retryable(RetrySchedule {
                error_kind: "server_error",
                error_code: Some(*error_code),
                retry_after_secs: None,
            })
        }
        TelegramError::Api { error_code, .. } => FailureClass::Permanent {
            error_kind: match error_code {
                400 => "api_bad_request",
                401 => "api_unauthorized",
                403 => "api_forbidden",
                404 => "api_not_found",
                409 => "api_conflict",
                _ => "api_error",
            },
            error_code: Some(*error_code),
        },
        TelegramError::InvalidResponse(_) => FailureClass::Permanent {
            error_kind: "invalid_response",
            error_code: None,
        },
        TelegramError::InvalidRequest(_) => FailureClass::Permanent {
            error_kind: "invalid_request",
            error_code: None,
        },
        TelegramError::InvalidBaseUrl => FailureClass::Permanent {
            error_kind: "invalid_base_url",
            error_code: None,
        },
        TelegramError::FileTooLarge => FailureClass::Permanent {
            error_kind: "file_too_large",
            error_code: None,
        },
    }
}

fn api_error_code(error: &TelegramError) -> Option<i64> {
    match error {
        TelegramError::Api { error_code, .. } => Some(*error_code),
        _ => None,
    }
}

fn retry_delay_ms(
    backoff: OutboxBackoff,
    attempts: u32,
    schedule: RetrySchedule,
    jitter_fraction: f64,
) -> u64 {
    if let Some(retry_after_secs) = schedule.retry_after_secs {
        retry_after_secs.saturating_mul(1_000)
    } else {
        backoff.delay_ms(attempts, jitter_fraction)
    }
}

fn add_millis(now_ms: i64, delay_ms: u64) -> i64 {
    now_ms.saturating_add(i64::try_from(delay_ms).unwrap_or(i64::MAX))
}

fn now_jitter_fraction() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.subsec_nanos());
    f64::from(nanos) / 1_000_000_000.0
}

/// Current Unix time in milliseconds.
pub(crate) fn unix_ms_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| {
            i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
        })
}

/// Builds the outbox rows for an agent final answer.
pub(crate) fn build_final_answer_messages(
    run_id: i64,
    chat_id: i64,
    text: &str,
    created_at_ms: i64,
) -> Vec<NewOutboxMessage> {
    if text.is_empty() {
        return Vec::new();
    }
    if utf16_len(text) > DOCUMENT_THRESHOLD_UTF16_UNITS {
        return vec![
            NewOutboxMessage::document(
                chat_id,
                RESPONSE_DOCUMENT_FILENAME,
                text.as_bytes().to_vec(),
                Some(RESPONSE_DOCUMENT_CAPTION),
                Some(text),
                created_at_ms,
            )
            .as_final_answer(run_id, format!("final:{run_id}:document")),
        ];
    }
    build_final_answer_chunk_messages(run_id, chat_id, text, created_at_ms)
}

/// Builds formatted HTML/plain chunks for a final answer within the 4000
/// UTF-16-unit Telegram-safe budget.
pub(crate) fn build_final_answer_chunk_messages(
    run_id: i64,
    chat_id: i64,
    text: &str,
    created_at_ms: i64,
) -> Vec<NewOutboxMessage> {
    split_for_telegram(text, TELEGRAM_SAFE_MESSAGE_UTF16_UNITS)
        .into_iter()
        .enumerate()
        .map(|(index, chunk)| {
            let html = markdown_to_telegram_html(&chunk);
            let message = if html.is_empty() {
                NewOutboxMessage::text(chat_id, chunk, created_at_ms)
            } else {
                NewOutboxMessage::html(chat_id, html, chunk, created_at_ms)
            };
            message.as_final_answer(run_id, format!("final:{run_id}:chunk:{index}"))
        })
        .collect()
}

/// Builds outbox rows for a terminal run notice.
pub(crate) fn build_run_notice_messages(
    run_id: i64,
    chat_id: i64,
    text: &str,
    created_at_ms: i64,
) -> Vec<NewOutboxMessage> {
    split_message(text, crate::dialogue::TELEGRAM_MAX_MESSAGE_CHARS)
        .into_iter()
        .enumerate()
        .map(|(index, chunk)| {
            NewOutboxMessage::text(chat_id, chunk, created_at_ms)
                .as_run_notice(run_id, format!("run-notice:{run_id}:{index}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_is_bounded_exponential_with_deterministic_jitter() {
        let backoff = OutboxBackoff::new(1_000, 300_000);
        assert_eq!(
            backoff,
            OutboxBackoff::new(
                DEFAULT_OUTBOX_BASE_BACKOFF_MS,
                DEFAULT_OUTBOX_MAX_BACKOFF_MS
            )
        );
        let expected = [
            (1, 1_000),
            (2, 2_000),
            (3, 4_000),
            (4, 8_000),
            (8, 128_000),
            (9, 256_000),
            (10, 300_000),
            (32, 300_000),
            (u32::MAX, 300_000),
        ];
        for (attempt, expected) in expected {
            assert_eq!(
                backoff.base_delay_ms(attempt),
                expected,
                "attempt {attempt}"
            );
            assert_eq!(backoff.delay_ms(attempt, 1.0), expected);
            let half = backoff.delay_ms(attempt, 0.0);
            assert_eq!(half, expected / 2);
            let mid = backoff.delay_ms(attempt, 0.5);
            assert!(mid >= half && mid <= expected, "{mid}");
            assert_eq!(backoff.delay_ms(attempt, f64::NAN), half);
            assert_eq!(backoff.delay_ms(attempt, -1.0), half);
            assert_eq!(backoff.delay_ms(attempt, 2.0), expected);
        }
        assert_eq!(OutboxBackoff::new(100, 10).base_delay_ms(1), 100);
    }

    #[test]
    fn retry_after_overrides_backoff_and_network_uses_jittered_backoff() {
        let backoff = OutboxBackoff::new(1_000, 300_000);
        let rate_limited = RetrySchedule {
            error_kind: "rate_limited",
            error_code: Some(429),
            retry_after_secs: Some(7),
        };
        assert_eq!(retry_delay_ms(backoff, 1, rate_limited, 0.0), 7_000);
        let missing_retry_after = RetrySchedule {
            retry_after_secs: None,
            ..rate_limited
        };
        assert_eq!(retry_delay_ms(backoff, 1, missing_retry_after, 0.5), 750);
        assert_eq!(add_millis(1_000, 7_000), 8_000);
        assert_eq!(add_millis(i64::MAX - 1, 7_000), i64::MAX);
    }
}
