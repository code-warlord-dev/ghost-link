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

    telegram
        .set_my_commands(&BotCommand::default_commands())
        .await?;
    tracing::info!("Telegram bot commands registered");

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

    lifecycle::wait_for_shutdown_signal().await;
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

    use ghost_link_store::Store;

    use super::*;
    use crate::lifecycle::shutdown_channel;
    use crate::test_support::{MockOpencode, MockTelegram, wait_for};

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
