#![forbid(unsafe_code)]

//! Daemon composition root for GhostLink.
//!
//! `ghost-linkd` assembles fail-fast configuration, redacted structured
//! logging, state-directory preparation, a single-instance lock, the SQLite
//! store, Telegram and OpenCode clients, the OpenCode-aware dialogue handler,
//! and two concurrent loops: Telegram long polling for inbound updates and an
//! OpenCode SSE subscription with reconnect and reconciliation. Informational
//! replies, notices, and final answers are delivered through the durable
//! SQLite outbox worker started at daemon startup.
//!
//! On systemd hosts the process also speaks the minimal notify protocol
//! (`READY=1`, `STOPPING=1`, watchdog pings), handles SIGTERM/SIGINT with a
//! graceful shutdown and clean-shutdown marker, holds a best-effort sleep
//! inhibitor while runs are active, and records crash notices for the next
//! startup.

mod config;
mod credentials;
mod dialogue;
#[cfg(test)]
mod dialogue_tests;
mod events;
mod format;
mod inhibit;
mod lifecycle;
mod lock;
mod logging;
mod menu;
mod notify;
mod outbox;
#[cfg(test)]
mod outbox_tests;
mod pdf;
mod poller;
mod ratelimit;
mod state_dir;
mod streaming;
#[cfg(test)]
#[allow(dead_code)]
mod test_support;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use clap::Parser;
use ghost_link_opencode::OpencodeClient;
use ghost_link_store::Store;
use ghost_link_tg::{BotCommand, TelegramClient};
use thiserror::Error;

use crate::config::Config;
use crate::dialogue::Dialogue;
use crate::events::EventRuntime;
use crate::notify::{Notifier, NotifyState};

/// Initial polling retry delay after a failed iteration.
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
/// Maximum polling retry delay after repeated failures.
const MAX_BACKOFF: Duration = Duration::from_secs(30);
/// Maximum wait for poll/event loops to finish after shutdown is requested.
const LOOP_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);
/// Maximum wait for the sleep-inhibitor task (includes child release grace).
const INHIBIT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(7);
/// Maximum wait for the watchdog task to stop.
const WATCHDOG_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);
/// Maximum wait for the outbox worker to stop gracefully before aborting.
const OUTBOX_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

/// Command-line arguments for `ghost-linkd`.
#[derive(Debug, Parser)]
#[command(
    name = "ghost-linkd",
    version,
    about = "GhostLink daemon: control a local OpenCode agent from Telegram."
)]
struct Cli {
    /// Path to the TOML configuration file.
    #[arg(long, env = "GHOSTLINK_CONFIG", value_name = "PATH")]
    config: PathBuf,

    /// Directory for the SQLite database and instance lock file.
    #[arg(long, env = "GHOSTLINK_STATE_DIR", value_name = "PATH")]
    state_dir: Option<PathBuf>,

    /// Validate the configuration and exit without starting the daemon.
    #[arg(long)]
    check_config: bool,
}

/// Errors that stop daemon startup.
#[derive(Debug, Error)]
enum DaemonError {
    /// State directory resolution or preparation failed.
    #[error(transparent)]
    StateDir(#[from] state_dir::StateDirError),
    /// Instance lock acquisition failed.
    #[error(transparent)]
    Lock(#[from] lock::LockError),
    /// SQLite store initialization failed.
    #[error(transparent)]
    Store(#[from] ghost_link_store::StoreError),
    /// Credential loading failed.
    #[error(transparent)]
    Credentials(#[from] credentials::CredentialError),
    /// OpenCode client construction failed.
    #[error(transparent)]
    Opencode(#[from] ghost_link_opencode::OpencodeError),
    /// Telegram startup call or client construction failed.
    #[error(transparent)]
    Telegram(#[from] ghost_link_tg::TelegramError),
    /// No trusted project directory was configured.
    #[error("configuration does not contain a trusted project")]
    MissingProject,
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();

    if let Err(error) = logging::init_logging() {
        eprintln!("failed to initialize logging: {error}");
        return ExitCode::FAILURE;
    }

    let config = match Config::load(&cli.config) {
        Ok(config) => config,
        Err(error) => {
            tracing::error!(error = %error, "failed to load configuration");
            return ExitCode::FAILURE;
        }
    };
    logging::log_loaded_config(&config);
    tracing::info!("configuration is valid");

    if cli.check_config {
        return ExitCode::SUCCESS;
    }

    match run_daemon(&cli, &config).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = %error, "daemon stopped with error");
            ExitCode::FAILURE
        }
    }
}

async fn run_daemon(cli: &Cli, config: &Config) -> Result<(), DaemonError> {
    let state_directory = state_dir::resolve_state_dir_from_env(cli.state_dir.clone())?;
    state_dir::prepare_state_directory(&state_directory)?;

    let lock_path = state_directory.join(state_dir::LOCK_FILE_NAME);
    let _instance_lock = lock::InstanceLock::acquire(&lock_path)?;

    let database_path = state_directory.join(state_dir::DB_FILE_NAME);
    let store = Arc::new(Mutex::new(Store::open(&database_path)?));
    tracing::info!("state directory ready, instance lock acquired, store opened");

    let token = credentials::load_telegram_token()?;
    tracing::info!("Telegram bot token loaded");
    let opencode_password = credentials::load_opencode_password()?;
    tracing::info!("OpenCode password loaded");

    if config.projects.is_empty() {
        return Err(DaemonError::MissingProject);
    }

    let telegram = Arc::new(TelegramClient::new(token)?);
    let opencode = Arc::new(OpencodeClient::new(
        config.opencode.url.clone(),
        opencode_password,
        Duration::from_secs(config.timeouts.http_request_secs),
    )?);
    run_daemon_with_services(
        config,
        store,
        telegram,
        opencode,
        menu::MenuTimeouts::default(),
        lifecycle::wait_for_shutdown_signal(),
    )
    .await
}

async fn run_daemon_with_services(
    config: &Config,
    store: Arc<Mutex<Store>>,
    telegram: Arc<TelegramClient>,
    opencode: Arc<OpencodeClient>,
    menu_timeouts: menu::MenuTimeouts,
    shutdown_wait: impl std::future::Future<Output = ()>,
) -> Result<(), DaemonError> {
    let dialogue = Arc::new(
        Dialogue::new(
            Arc::clone(&telegram),
            opencode,
            Arc::clone(&store),
            config.projects.clone(),
            config.timeouts.confirmation_ttl_secs,
        )
        .with_stale_message_secs(config.timeouts.stale_message_secs)
        .with_voice_transcription_model(config.voice.transcription_model.as_deref()),
    );

    telegram.delete_webhook().await?;
    tracing::info!("Telegram webhook disabled for long polling");

    // Menu synchronization is best-effort: only positive allowlisted private
    // chats receive a scoped menu, failures/timeouts are logged statically, and
    // startup must continue to READY regardless of Telegram menu errors.
    let menu_chat_ids = lifecycle::allowed_private_chat_ids(&config.telegram.allowed_user_ids);
    let commands = BotCommand::default_commands();
    let menu_report =
        menu::sync_command_menu(&telegram, &menu_chat_ids, &commands, menu_timeouts.sync).await;
    tracing::info!(
        targets = menu_report.targets,
        registered = menu_report.succeeded,
        failed = menu_report.failed,
        timed_out = menu_report.timed_out,
        commands = commands.len(),
        "Telegram bot commands registered"
    );
    if menu_report.has_failures() {
        tracing::warn!(
            operation = "set",
            targets = menu_report.targets,
            failed = menu_report.failed,
            timed_out = menu_report.timed_out,
            "Telegram command menu sync had failures; startup continues"
        );
    }

    // Startup is now past every fallible network/credential step: record the
    // lifecycle marker and enqueue a one-time crash notice before READY.
    let notifier = Notifier::from_env();
    let startup = lifecycle::record_daemon_startup(
        &store,
        &config.telegram.allowed_user_ids,
        outbox::unix_ms_now(),
    )?;
    if startup.inserted > 0 {
        dialogue.outbox_wake().notify();
    }
    tracing::info!(
        started_at_ms = startup.started_at_ms,
        restart_notices = startup.inserted,
        "daemon lifecycle state recorded"
    );

    let outbox_worker = Arc::new(outbox::OutboxWorker::new(Arc::clone(&dialogue))).start();

    let poller = poller::Poller::new(
        Arc::clone(&telegram),
        Arc::clone(&dialogue),
        config.telegram.allowed_user_ids.clone(),
    )
    .with_rate_limits(config.rate_limits);
    let dialogue_for_shutdown = Arc::clone(&dialogue);
    let event_runtime = EventRuntime::new(dialogue);

    let (shutdown_handle, shutdown_signal) = lifecycle::shutdown_channel();
    let inhibit_task =
        tokio::spawn(inhibit::InhibitMonitor::new(Arc::clone(&store)).run(shutdown_signal.clone()));
    let watchdog_task = notify::watchdog_config_from_env().map(|config| {
        let notifier = notifier.clone();
        let signal = shutdown_signal.clone();
        tokio::spawn(async move {
            notify::watchdog_loop(notifier, config.interval, signal).await;
        })
    });
    tracing::info!(
        poll_timeout_secs = poller::DEFAULT_POLL_TIMEOUT_SECS,
        "starting Telegram long-polling and OpenCode event loops"
    );
    let poll_task = tokio::spawn(poll_loop(poller, shutdown_signal.clone()));
    let event_task = tokio::spawn(async move {
        event_runtime.run_loop_with_shutdown(shutdown_signal).await;
    });
    notifier.notify(NotifyState::Ready);
    tracing::info!("daemon ready");

    shutdown_wait.await;
    tracing::info!("shutdown signal received; stopping tasks");
    shutdown_handle.trigger();
    notifier.notify(NotifyState::Stopping);

    join_with_timeout(poll_task, LOOP_SHUTDOWN_TIMEOUT).await;
    join_with_timeout(event_task, LOOP_SHUTDOWN_TIMEOUT).await;
    dialogue_for_shutdown.shutdown_background_tasks().await;
    join_with_timeout(inhibit_task, INHIBIT_SHUTDOWN_TIMEOUT).await;
    if let Some(task) = watchdog_task {
        join_with_timeout(task, WATCHDOG_SHUTDOWN_TIMEOUT).await;
    }
    if tokio::time::timeout(OUTBOX_SHUTDOWN_TIMEOUT, outbox_worker.shutdown())
        .await
        .is_err()
    {
        tracing::warn!("outbox worker did not stop within timeout; aborted");
    }

    // Clear the scoped command menu after all background tasks have stopped
    // and before writing the clean-shutdown marker. The clear has a bounded
    // total timeout, is best-effort, and never prevents the marker/exit 0.
    let clear_report =
        menu::clear_command_menu(&telegram, &menu_chat_ids, menu_timeouts.clear).await;
    tracing::info!(
        targets = clear_report.targets,
        cleared = clear_report.succeeded,
        failed = clear_report.failed,
        timed_out = clear_report.timed_out,
        "Telegram bot command menu cleared"
    );
    if clear_report.has_failures() {
        tracing::warn!(
            operation = "delete",
            targets = clear_report.targets,
            failed = clear_report.failed,
            timed_out = clear_report.timed_out,
            "Telegram command menu cleanup had failures; continuing shutdown"
        );
    }

    match lifecycle::mark_clean_shutdown(&store) {
        Ok(()) => tracing::info!("clean shutdown marker recorded"),
        Err(error) => tracing::warn!(
            error = %error,
            "failed to record clean shutdown marker"
        ),
    }
    Ok(())
}

async fn join_with_timeout(mut handle: tokio::task::JoinHandle<()>, timeout: Duration) {
    if tokio::time::timeout(timeout, &mut handle).await.is_err() {
        handle.abort();
        let _ = handle.await;
    }
}

async fn poll_loop(mut poller: poller::Poller, mut shutdown: lifecycle::ShutdownSignal) {
    let mut backoff = INITIAL_BACKOFF;
    loop {
        if shutdown.is_requested() {
            break;
        }
        let poll_result = tokio::select! {
            result = poller.poll_once() => result,
            () = shutdown.requested() => break,
        };
        match poll_result {
            Ok(report) => {
                backoff = INITIAL_BACKOFF;
                if report.fetched == 0 {
                    tracing::debug!("poll returned no updates");
                } else {
                    tracing::info!(
                        fetched = report.fetched,
                        inserted = report.inserted,
                        dispatched = report.dispatched,
                        rejected = report.rejected,
                        rate_limited = report.rate_limited,
                        stopped = report.stopped,
                        unsupported = report.unsupported,
                        "poll batch processed"
                    );
                }
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    backoff_secs = backoff.as_secs(),
                    "polling iteration failed; backing off"
                );
                tokio::select! {
                    () = shutdown.requested() => break,
                    () = tokio::time::sleep(backoff) => {}
                }
                backoff = backoff.saturating_mul(2).min(MAX_BACKOFF);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use ghost_link_store::{RUNTIME_STATE_CLEAN_SHUTDOWN, Store};
    use serde_json::json;

    use super::*;
    use crate::config::{
        OpencodeConfig, RateLimitsConfig, TelegramConfig, TimeoutsConfig, VoiceConfig,
    };
    use crate::lifecycle::shutdown_channel;
    use crate::test_support::{
        LogCapture, MockOpencode, MockTelegram, TEST_TELEGRAM_TOKEN, wait_for,
    };

    const OWNER_CHAT_A: u64 = 383_333_111;
    const OWNER_CHAT_B: u64 = 383_333_333;

    fn daemon_config(opencode: &MockOpencode, allowed_user_ids: Vec<u64>) -> Config {
        Config {
            telegram: TelegramConfig { allowed_user_ids },
            opencode: OpencodeConfig {
                url: opencode.url(),
            },
            projects: BTreeMap::from([(
                "ghostlink".to_owned(),
                PathBuf::from("/tmp/ghostlink-test-project"),
            )]),
            timeouts: TimeoutsConfig::default(),
            rate_limits: RateLimitsConfig::default(),
            voice: VoiceConfig::default(),
        }
    }

    async fn wait_for_poll_then_snapshot(
        telegram: Arc<MockTelegram>,
        snapshot: Arc<Mutex<Option<Vec<String>>>>,
        shutdown_at: Arc<Mutex<Option<Instant>>>,
    ) {
        wait_for(Duration::from_secs(2), || {
            telegram
                .requests()
                .iter()
                .any(|request| request.path() == "/bottest-token/getUpdates")
        })
        .await;
        tokio::time::sleep(Duration::from_millis(25)).await;
        if let Ok(mut guard) = snapshot.lock() {
            *guard = Some(
                telegram
                    .requests()
                    .into_iter()
                    .map(|request| request.path().to_owned())
                    .collect(),
            );
        }
        if let Ok(mut guard) = shutdown_at.lock() {
            *guard = Some(Instant::now());
        }
    }

    async fn wait_for_poll(telegram: Arc<MockTelegram>) {
        wait_for(Duration::from_secs(2), || {
            telegram
                .requests()
                .iter()
                .any(|request| request.path() == "/bottest-token/getUpdates")
        })
        .await;
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    #[tokio::test]
    async fn startup_syncs_scoped_menu_for_allowlisted_owners_and_shutdown_clears_it() {
        let telegram = Arc::new(MockTelegram::start().await);
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let config = daemon_config(&opencode, vec![OWNER_CHAT_B, OWNER_CHAT_A]);
        let logs = LogCapture::start();
        let snapshot = Arc::new(Mutex::new(None));
        let shutdown_at = Arc::new(Mutex::new(None));

        let result = run_daemon_with_services(
            &config,
            Arc::clone(&store),
            Arc::new(telegram.client()),
            Arc::new(opencode.client()),
            menu::MenuTimeouts::default(),
            wait_for_poll_then_snapshot(
                Arc::clone(&telegram),
                Arc::clone(&snapshot),
                Arc::clone(&shutdown_at),
            ),
        )
        .await;
        assert!(
            result.is_ok(),
            "daemon should shut down cleanly: {result:?}"
        );
        assert!(
            store
                .lock()
                .expect("store lock")
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("clean marker")
                == Some(1)
        );

        let expected_commands = json!(BotCommand::default_commands());
        let set_requests = telegram.set_my_commands_requests();
        assert_eq!(set_requests.len(), 2);
        let mut set_chats: Vec<i64> = set_requests
            .iter()
            .map(|body| {
                assert_eq!(body["commands"], expected_commands);
                assert_eq!(body["scope"]["type"], "chat");
                assert!(body.get("language_code").is_none());
                body["scope"]["chat_id"].as_i64().expect("chat_id")
            })
            .collect();
        set_chats.sort_unstable();
        assert_eq!(set_chats, vec![OWNER_CHAT_A as i64, OWNER_CHAT_B as i64]);

        let delete_requests = telegram.delete_my_commands_requests();
        assert_eq!(delete_requests.len(), 2);
        let mut delete_chats: Vec<i64> = delete_requests
            .iter()
            .map(|body| {
                assert_eq!(
                    body.as_object().map(|object| object.len()),
                    Some(1),
                    "deleteMyCommands body must contain only scope: {body}"
                );
                assert_eq!(body["scope"]["type"], "chat");
                body["scope"]["chat_id"].as_i64().expect("chat_id")
            })
            .collect();
        delete_chats.sort_unstable();
        assert_eq!(delete_chats, vec![OWNER_CHAT_A as i64, OWNER_CHAT_B as i64]);

        let pre_shutdown = snapshot
            .lock()
            .expect("snapshot lock")
            .clone()
            .expect("snapshot captured before shutdown");
        assert!(
            pre_shutdown
                .iter()
                .any(|path| path == "/bottest-token/setMyCommands")
        );
        assert!(
            !pre_shutdown
                .iter()
                .any(|path| path == "/bottest-token/deleteMyCommands"),
            "menu must not be cleared before graceful shutdown"
        );

        let captured = logs.contents();
        assert!(
            captured.contains("Telegram bot commands registered"),
            "{captured}"
        );
        assert!(captured.contains("daemon ready"), "{captured}");
        assert!(
            captured.contains("Telegram bot command menu cleared"),
            "{captured}"
        );
        assert!(
            captured.contains("clean shutdown marker recorded"),
            "{captured}"
        );
        assert!(!captured.contains(TEST_TELEGRAM_TOKEN), "{captured}");
        assert!(!captured.contains(&OWNER_CHAT_A.to_string()), "{captured}");
        assert!(!captured.contains(&OWNER_CHAT_B.to_string()), "{captured}");
    }

    #[tokio::test]
    async fn startup_menu_failure_is_best_effort_static_and_daemon_stays_ready() {
        let telegram = Arc::new(MockTelegram::start().await);
        telegram.fail_next_set_my_commands(
            400,
            "Bad Request test-token SECRET_MENU_FAILURE_DESCRIPTION",
        );
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let config = daemon_config(&opencode, vec![OWNER_CHAT_A]);
        let logs = LogCapture::start();

        let result = run_daemon_with_services(
            &config,
            Arc::clone(&store),
            Arc::new(telegram.client()),
            Arc::new(opencode.client()),
            menu::MenuTimeouts {
                sync: Duration::from_millis(200),
                clear: Duration::from_secs(1),
            },
            wait_for_poll(Arc::clone(&telegram)),
        )
        .await;
        assert!(
            result.is_ok(),
            "menu failure must not fail startup: {result:?}"
        );
        assert!(
            store
                .lock()
                .expect("store lock")
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("clean marker")
                == Some(1)
        );
        assert_eq!(telegram.set_my_commands_requests().len(), 1);
        assert_eq!(telegram.delete_my_commands_requests().len(), 1);

        let captured = logs.contents();
        assert!(
            captured.contains("Telegram bot commands registered"),
            "{captured}"
        );
        assert!(captured.contains("daemon ready"), "{captured}");
        assert!(captured.contains("error_kind=\"api\""), "{captured}");
        assert!(captured.contains("status=400"), "{captured}");
        assert!(
            captured.contains("clean shutdown marker recorded"),
            "{captured}"
        );
        assert!(!captured.contains(TEST_TELEGRAM_TOKEN), "{captured}");
        assert!(
            !captured.contains("SECRET_MENU_FAILURE_DESCRIPTION"),
            "{captured}"
        );
        assert!(!captured.contains(&OWNER_CHAT_A.to_string()), "{captured}");
    }

    #[tokio::test]
    async fn startup_menu_timeout_is_best_effort_and_bounded() {
        let telegram = Arc::new(MockTelegram::start().await);
        telegram.delay_next_set_my_commands(Duration::from_secs(2));
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let config = daemon_config(&opencode, vec![OWNER_CHAT_A]);
        let logs = LogCapture::start();

        let result = tokio::time::timeout(
            Duration::from_secs(2),
            run_daemon_with_services(
                &config,
                Arc::clone(&store),
                Arc::new(telegram.client()),
                Arc::new(opencode.client()),
                menu::MenuTimeouts {
                    sync: Duration::from_millis(50),
                    clear: Duration::from_secs(1),
                },
                wait_for_poll(Arc::clone(&telegram)),
            ),
        )
        .await
        .expect("startup/shutdown must not wait for the slow menu response");
        assert!(
            result.is_ok(),
            "menu timeout must not fail startup: {result:?}"
        );
        assert!(
            store
                .lock()
                .expect("store lock")
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("clean marker")
                == Some(1)
        );

        let captured = logs.contents();
        assert!(
            captured.contains("Telegram bot commands registered"),
            "{captured}"
        );
        assert!(captured.contains("daemon ready"), "{captured}");
        assert!(captured.contains("error_kind=\"timeout\""), "{captured}");
        assert!(
            captured.contains("clean shutdown marker recorded"),
            "{captured}"
        );
        assert!(!captured.contains(TEST_TELEGRAM_TOKEN), "{captured}");
    }

    #[tokio::test]
    async fn shutdown_menu_delete_failure_still_marks_clean_and_does_not_leak() {
        let telegram = Arc::new(MockTelegram::start().await);
        telegram.fail_next_delete_my_commands(
            500,
            "Internal Server Error test-token SECRET_DELETE_FAILURE_DESCRIPTION",
        );
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let config = daemon_config(&opencode, vec![OWNER_CHAT_A]);
        let logs = LogCapture::start();
        let snapshot = Arc::new(Mutex::new(None));
        let shutdown_at = Arc::new(Mutex::new(None));

        let result = run_daemon_with_services(
            &config,
            Arc::clone(&store),
            Arc::new(telegram.client()),
            Arc::new(opencode.client()),
            menu::MenuTimeouts {
                sync: Duration::from_secs(1),
                clear: Duration::from_millis(200),
            },
            wait_for_poll_then_snapshot(
                Arc::clone(&telegram),
                Arc::clone(&snapshot),
                Arc::clone(&shutdown_at),
            ),
        )
        .await;
        assert!(
            result.is_ok(),
            "delete failure must not fail shutdown: {result:?}"
        );
        assert!(
            store
                .lock()
                .expect("store lock")
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("clean marker")
                == Some(1)
        );
        let triggered = shutdown_at
            .lock()
            .expect("timing lock")
            .expect("shutdown trigger recorded");
        assert!(
            triggered.elapsed() < Duration::from_secs(1),
            "shutdown must stay prompt after menu delete failure"
        );

        let captured = logs.contents();
        assert!(
            captured.contains("Telegram bot command menu cleared"),
            "{captured}"
        );
        assert!(captured.contains("error_kind=\"api\""), "{captured}");
        assert!(captured.contains("status=500"), "{captured}");
        assert!(
            captured.contains("clean shutdown marker recorded"),
            "{captured}"
        );
        assert!(!captured.contains(TEST_TELEGRAM_TOKEN), "{captured}");
        assert!(
            !captured.contains("SECRET_DELETE_FAILURE_DESCRIPTION"),
            "{captured}"
        );
        assert_eq!(telegram.delete_my_commands_requests().len(), 1);
    }

    #[tokio::test]
    async fn shutdown_menu_delete_timeout_is_bounded_and_still_marks_clean() {
        let telegram = Arc::new(MockTelegram::start().await);
        telegram.delay_next_delete_my_commands(Duration::from_secs(2));
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let config = daemon_config(&opencode, vec![OWNER_CHAT_A]);
        let logs = LogCapture::start();
        let snapshot = Arc::new(Mutex::new(None));
        let shutdown_at = Arc::new(Mutex::new(None));

        let result = tokio::time::timeout(
            Duration::from_secs(2),
            run_daemon_with_services(
                &config,
                Arc::clone(&store),
                Arc::new(telegram.client()),
                Arc::new(opencode.client()),
                menu::MenuTimeouts {
                    sync: Duration::from_secs(1),
                    clear: Duration::from_millis(50),
                },
                wait_for_poll_then_snapshot(
                    Arc::clone(&telegram),
                    Arc::clone(&snapshot),
                    Arc::clone(&shutdown_at),
                ),
            ),
        )
        .await
        .expect("shutdown must not wait for the slow menu delete response");
        assert!(
            result.is_ok(),
            "delete timeout must not fail shutdown: {result:?}"
        );
        assert!(
            store
                .lock()
                .expect("store lock")
                .get_runtime_state(RUNTIME_STATE_CLEAN_SHUTDOWN)
                .expect("clean marker")
                == Some(1)
        );
        let triggered = shutdown_at
            .lock()
            .expect("timing lock")
            .expect("shutdown trigger recorded");
        assert!(
            triggered.elapsed() < Duration::from_secs(1),
            "shutdown must stay prompt after menu delete timeout"
        );

        let captured = logs.contents();
        assert!(
            captured.contains("Telegram bot command menu cleared"),
            "{captured}"
        );
        assert!(captured.contains("error_kind=\"timeout\""), "{captured}");
        assert!(
            captured.contains("clean shutdown marker recorded"),
            "{captured}"
        );
        assert!(!captured.contains(TEST_TELEGRAM_TOKEN), "{captured}");
        assert_eq!(telegram.delete_my_commands_requests().len(), 1);
    }

    #[tokio::test]
    async fn poll_loop_stops_promptly_during_retry_backoff_on_shutdown() {
        let telegram = MockTelegram::start().await;
        let opencode = MockOpencode::start().await;
        let store = Arc::new(Mutex::new(Store::open_in_memory().expect("open store")));
        let telegram_client = Arc::new(telegram.client());
        let dialogue = Arc::new(Dialogue::new(
            Arc::clone(&telegram_client),
            Arc::new(opencode.client()),
            store,
            BTreeMap::from([(
                "ghostlink".to_owned(),
                PathBuf::from("/tmp/ghostlink-test-project"),
            )]),
            300,
        ));
        let poller = poller::Poller::new(telegram_client, dialogue, vec![123_456_789]);
        telegram.fail_next_get_updates(500, "mock failure");
        let (handle, signal) = shutdown_channel();
        let task = tokio::spawn(poll_loop(poller, signal));
        wait_for(Duration::from_secs(2), || {
            telegram
                .requests()
                .iter()
                .any(|request| request.path() == "/bottest-token/getUpdates")
        })
        .await;
        let started = std::time::Instant::now();
        handle.trigger();
        tokio::time::timeout(Duration::from_millis(500), task)
            .await
            .expect("poll loop stops during backoff")
            .expect("join poll loop");
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "shutdown should not wait for the 1s backoff"
        );
    }
}
