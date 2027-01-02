//! Scoped Telegram command-menu lifecycle helpers (ADR-0007 §6).
//!
//! Startup and future mode/command-list changes synchronize the command menu
//! only for positive allowlisted owner private chats using
//! `setMyCommands` with a per-chat scope. Graceful shutdown clears the same
//! scoped menu with `deleteMyCommands`. Every operation runs under a bounded
//! total timeout and is strictly best-effort: failures and timeouts log only
//! static operation/error-kind/HTTP-status fields and counts, never chat IDs,
//! command descriptions, tokens, or Telegram error descriptions.

use std::time::{Duration, Instant};

use ghost_link_tg::{BotCommand, TelegramClient, TelegramError};

/// Total time budget for one startup/menu-refresh sync across all owner chats.
pub(crate) const MENU_SYNC_TIMEOUT: Duration = Duration::from_secs(5);
/// Total time budget for graceful-shutdown menu cleanup across all owner chats.
pub(crate) const MENU_CLEAR_TIMEOUT: Duration = Duration::from_secs(5);

/// Injectable menu operation timeouts (production uses the defaults above).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct MenuTimeouts {
    /// Bounded total sync budget.
    pub(crate) sync: Duration,
    /// Bounded total clear budget.
    pub(crate) clear: Duration,
}

impl Default for MenuTimeouts {
    fn default() -> Self {
        Self {
            sync: MENU_SYNC_TIMEOUT,
            clear: MENU_CLEAR_TIMEOUT,
        }
    }
}

/// Static summary of one scoped menu operation across owner chats.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct MenuOperationReport {
    /// Number of positive unique target chats attempted.
    pub(crate) targets: usize,
    /// Requests that returned Telegram's boolean `true`.
    pub(crate) succeeded: usize,
    /// Requests that returned `false` or a sanitized client error.
    pub(crate) failed: usize,
    /// Requests that exhausted the bounded total budget.
    pub(crate) timed_out: usize,
}

impl MenuOperationReport {
    /// Returns whether any target failed or timed out.
    pub(crate) const fn has_failures(self) -> bool {
        self.failed > 0 || self.timed_out > 0
    }
}

/// Returns positive, sorted, deduplicated chat IDs.
fn normalized_chat_ids(chat_ids: &[i64]) -> Vec<i64> {
    let mut ids: Vec<i64> = chat_ids
        .iter()
        .copied()
        .filter(|chat_id| *chat_id > 0)
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

fn remaining_budget(deadline: Option<Instant>) -> Option<Duration> {
    let deadline = deadline?;
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
}

fn log_failure(operation: &'static str, error: &TelegramError) {
    match error {
        TelegramError::Api { error_code, .. } => {
            tracing::warn!(
                operation,
                error_kind = "api",
                status = *error_code,
                "Telegram command menu request failed; continuing"
            );
        }
        other => {
            let error_kind = match other {
                TelegramError::Request(_) => "request",
                TelegramError::InvalidResponse(_) => "invalid_response",
                TelegramError::InvalidBaseUrl => "invalid_base_url",
                TelegramError::InvalidRequest(_) => "invalid_request",
                TelegramError::FileTooLarge => "file_too_large",
                TelegramError::Api { .. } => "api",
            };
            tracing::warn!(
                operation,
                error_kind,
                "Telegram command menu request failed; continuing"
            );
        }
    }
}

fn log_timeout(operation: &'static str) {
    tracing::warn!(
        operation,
        error_kind = "timeout",
        "Telegram command menu request timed out; continuing"
    );
}

fn log_false_result(operation: &'static str) {
    tracing::warn!(
        operation,
        error_kind = "false_result",
        "Telegram command menu request returned false; continuing"
    );
}

/// Synchronizes the scoped command menu for positive unique owner chat IDs.
///
/// Calls `setMyCommands` with `{commands, scope: {type: "chat", chat_id}}`
/// sequentially under one bounded total timeout. Failures and timeouts are
/// logged statically and returned in the report; this function never panics
/// or propagates an error, so startup can continue best-effort. Future mode or
/// command-list changes can call this same helper with an updated command list.
pub(crate) async fn sync_command_menu(
    telegram: &TelegramClient,
    chat_ids: &[i64],
    commands: &[BotCommand],
    timeout: Duration,
) -> MenuOperationReport {
    let chat_ids = normalized_chat_ids(chat_ids);
    let mut report = MenuOperationReport {
        targets: chat_ids.len(),
        ..MenuOperationReport::default()
    };
    let deadline = Instant::now().checked_add(timeout);
    for chat_id in chat_ids {
        let Some(remaining) = remaining_budget(deadline) else {
            report.timed_out += 1;
            log_timeout("set");
            continue;
        };
        match tokio::time::timeout(
            remaining,
            telegram.set_my_commands_for_chat(commands, chat_id),
        )
        .await
        {
            Ok(Ok(true)) => report.succeeded += 1,
            Ok(Ok(false)) => {
                report.failed += 1;
                log_false_result("set");
            }
            Ok(Err(error)) => {
                report.failed += 1;
                log_failure("set", &error);
            }
            Err(_) => {
                report.timed_out += 1;
                log_timeout("set");
            }
        }
    }
    report
}

/// Clears the scoped command menu for positive unique owner chat IDs.
///
/// Calls `deleteMyCommands` with `{scope: {type: "chat", chat_id}}`
/// sequentially under one bounded total timeout. Failures and timeouts are
/// logged statically and returned in the report; the function is idempotent
/// and never fails shutdown.
pub(crate) async fn clear_command_menu(
    telegram: &TelegramClient,
    chat_ids: &[i64],
    timeout: Duration,
) -> MenuOperationReport {
    let chat_ids = normalized_chat_ids(chat_ids);
    let mut report = MenuOperationReport {
        targets: chat_ids.len(),
        ..MenuOperationReport::default()
    };
    let deadline = Instant::now().checked_add(timeout);
    for chat_id in chat_ids {
        let Some(remaining) = remaining_budget(deadline) else {
            report.timed_out += 1;
            log_timeout("delete");
            continue;
        };
        match tokio::time::timeout(remaining, telegram.delete_my_commands_for_chat(chat_id)).await {
            Ok(Ok(true)) => report.succeeded += 1,
            Ok(Ok(false)) => {
                report.failed += 1;
                log_false_result("delete");
            }
            Ok(Err(error)) => {
                report.failed += 1;
                log_failure("delete", &error);
            }
            Err(_) => {
                report.timed_out += 1;
                log_timeout("delete");
            }
        }
    }
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{LogCapture, MockTelegram};

    const CHAT_A: i64 = 900_000_111;
    const CHAT_B: i64 = 900_000_222;
    const TEST_TOKEN: &str = "test-token";

    fn commands() -> Vec<BotCommand> {
        vec![
            BotCommand::new("start", "Start using GhostLink"),
            BotCommand::new("status", "Show GhostLink status"),
        ]
    }

    #[tokio::test]
    async fn sync_uses_scoped_menu_for_positive_unique_chats_only() {
        let telegram = MockTelegram::start().await;
        let client = telegram.client();
        let commands = commands();

        let report = sync_command_menu(
            &client,
            &[CHAT_B, -5, CHAT_A, 0, CHAT_B],
            &commands,
            Duration::from_secs(1),
        )
        .await;
        assert_eq!(
            report,
            MenuOperationReport {
                targets: 2,
                succeeded: 2,
                failed: 0,
                timed_out: 0,
            }
        );
        assert_eq!(
            telegram.set_my_commands_requests(),
            vec![
                serde_json::json!({
                    "commands": commands,
                    "scope": { "type": "chat", "chat_id": CHAT_A }
                }),
                serde_json::json!({
                    "commands": commands,
                    "scope": { "type": "chat", "chat_id": CHAT_B }
                }),
            ]
        );
        assert!(telegram.delete_my_commands_requests().is_empty());

        // Repeated sync is idempotent and creates no duplicates for the same targets.
        let repeated = sync_command_menu(
            &client,
            &[CHAT_A, CHAT_B],
            &commands,
            Duration::from_secs(1),
        )
        .await;
        assert_eq!(repeated.succeeded, 2);
        assert_eq!(telegram.set_my_commands_requests().len(), 4);
    }

    #[tokio::test]
    async fn sync_and_clear_skip_when_no_positive_chat_exists() {
        let telegram = MockTelegram::start().await;
        let client = telegram.client();

        let sync = sync_command_menu(&client, &[0, -1], &commands(), Duration::from_secs(1)).await;
        assert_eq!(sync.targets, 0);
        assert_eq!(sync.succeeded, 0);
        let clear = clear_command_menu(&client, &[], Duration::from_secs(1)).await;
        assert_eq!(clear.targets, 0);
        assert_eq!(clear.succeeded, 0);
        assert!(telegram.requests().is_empty());
    }

    #[tokio::test]
    async fn clear_is_scoped_idempotent_and_static_logged() {
        let telegram = MockTelegram::start().await;
        let client = telegram.client();

        let report =
            clear_command_menu(&client, &[CHAT_B, CHAT_A, CHAT_A], Duration::from_secs(1)).await;
        assert_eq!(report.targets, 2);
        assert_eq!(report.succeeded, 2);
        assert!(!report.has_failures());
        let second = clear_command_menu(&client, &[CHAT_A, CHAT_B], Duration::from_secs(1)).await;
        assert_eq!(second.succeeded, 2);

        let requests = telegram.delete_my_commands_requests();
        assert_eq!(
            requests,
            vec![
                serde_json::json!({ "scope": { "type": "chat", "chat_id": CHAT_A } }),
                serde_json::json!({ "scope": { "type": "chat", "chat_id": CHAT_B } }),
                serde_json::json!({ "scope": { "type": "chat", "chat_id": CHAT_A } }),
                serde_json::json!({ "scope": { "type": "chat", "chat_id": CHAT_B } }),
            ]
        );
        assert!(telegram.set_my_commands_requests().is_empty());
    }

    #[tokio::test]
    async fn sync_failure_logs_static_fields_without_secrets() {
        let telegram = MockTelegram::start().await;
        telegram.fail_next_set_my_commands(400, "Bad Request test-token SECRET_MENU_DESCRIPTION");
        let client = telegram.client();
        let logs = LogCapture::start();

        let report = sync_command_menu(
            &client,
            &[CHAT_A, CHAT_B],
            &commands(),
            Duration::from_secs(1),
        )
        .await;

        assert_eq!(report.targets, 2);
        assert_eq!(report.succeeded, 1);
        assert_eq!(report.failed, 1);
        assert_eq!(report.timed_out, 0);
        assert!(report.has_failures());

        let captured = logs.contents();
        assert!(captured.contains("error_kind=\"api\""), "{captured}");
        assert!(captured.contains("status=400"), "{captured}");
        assert!(captured.contains("operation=\"set\""), "{captured}");
        assert!(!captured.contains(TEST_TOKEN), "{captured}");
        assert!(!captured.contains("SECRET_MENU_DESCRIPTION"), "{captured}");
        assert!(!captured.contains(&CHAT_A.to_string()), "{captured}");
        assert!(!captured.contains(&CHAT_B.to_string()), "{captured}");
    }

    #[tokio::test]
    async fn sync_timeout_is_bounded_and_logs_static_fields() {
        let telegram = MockTelegram::start().await;
        telegram.delay_next_set_my_commands(Duration::from_secs(2));
        let client = telegram.client();
        let logs = LogCapture::start();
        let started = std::time::Instant::now();

        let report = sync_command_menu(
            &client,
            &[CHAT_A, CHAT_B],
            &commands(),
            Duration::from_millis(100),
        )
        .await;

        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(report.targets, 2);
        assert_eq!(report.succeeded, 0);
        assert_eq!(report.failed, 0);
        assert_eq!(report.timed_out, 2);
        assert!(report.has_failures());

        let captured = logs.contents();
        assert!(captured.contains("error_kind=\"timeout\""), "{captured}");
        assert!(captured.contains("operation=\"set\""), "{captured}");
        assert!(!captured.contains(TEST_TOKEN), "{captured}");
        assert!(!captured.contains(&CHAT_A.to_string()), "{captured}");
        assert!(!captured.contains(&CHAT_B.to_string()), "{captured}");
    }

    #[tokio::test]
    async fn clear_failure_logs_static_fields_without_secrets() {
        let telegram = MockTelegram::start().await;
        telegram.fail_next_delete_my_commands(
            500,
            "Internal Server Error test-token SECRET_DELETE_DESCRIPTION",
        );
        let client = telegram.client();
        let logs = LogCapture::start();

        let report = clear_command_menu(&client, &[CHAT_A, CHAT_B], Duration::from_secs(1)).await;

        assert_eq!(report.targets, 2);
        assert_eq!(report.succeeded, 1);
        assert_eq!(report.failed, 1);
        assert_eq!(report.timed_out, 0);

        let captured = logs.contents();
        assert!(captured.contains("error_kind=\"api\""), "{captured}");
        assert!(captured.contains("status=500"), "{captured}");
        assert!(captured.contains("operation=\"delete\""), "{captured}");
        assert!(!captured.contains(TEST_TOKEN), "{captured}");
        assert!(
            !captured.contains("SECRET_DELETE_DESCRIPTION"),
            "{captured}"
        );
        assert!(!captured.contains(&CHAT_A.to_string()), "{captured}");
        assert!(!captured.contains(&CHAT_B.to_string()), "{captured}");
    }

    #[tokio::test]
    async fn clear_timeout_is_bounded_and_logs_static_fields() {
        let telegram = MockTelegram::start().await;
        telegram.delay_next_delete_my_commands(Duration::from_secs(2));
        let client = telegram.client();
        let logs = LogCapture::start();
        let started = std::time::Instant::now();

        let report =
            clear_command_menu(&client, &[CHAT_A, CHAT_B], Duration::from_millis(100)).await;

        assert!(started.elapsed() < Duration::from_secs(1));
        assert_eq!(report.targets, 2);
        assert_eq!(report.succeeded, 0);
        assert_eq!(report.failed, 0);
        assert_eq!(report.timed_out, 2);

        let captured = logs.contents();
        assert!(captured.contains("error_kind=\"timeout\""), "{captured}");
        assert!(captured.contains("operation=\"delete\""), "{captured}");
        assert!(!captured.contains(TEST_TOKEN), "{captured}");
        assert!(!captured.contains(&CHAT_A.to_string()), "{captured}");
        assert!(!captured.contains(&CHAT_B.to_string()), "{captured}");
    }
}
