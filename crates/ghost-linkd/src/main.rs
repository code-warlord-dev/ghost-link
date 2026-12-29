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

mod config;
mod credentials;
mod dialogue;
#[cfg(test)]
mod dialogue_tests;
mod events;
mod format;
mod lock;
mod logging;
mod outbox;
#[cfg(test)]
mod outbox_tests;
mod poller;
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

/// Initial polling retry delay after a failed iteration.
const INITIAL_BACKOFF: Duration = Duration::from_secs(1);
/// Maximum polling retry delay after repeated failures.
const MAX_BACKOFF: Duration = Duration::from_secs(30);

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
        .with_stale_message_secs(config.timeouts.stale_message_secs),
    );

    telegram.delete_webhook().await?;
    tracing::info!("Telegram webhook disabled for long polling");

    telegram
        .set_my_commands(&BotCommand::default_commands())
        .await?;
    tracing::info!("Telegram bot commands registered");

    let _outbox_worker = Arc::new(outbox::OutboxWorker::new(Arc::clone(&dialogue))).start();

    let poller = poller::Poller::new(
        Arc::clone(&telegram),
        Arc::clone(&dialogue),
        config.telegram.allowed_user_ids.clone(),
    );
    let event_runtime = EventRuntime::new(dialogue);
    tracing::info!(
        poll_timeout_secs = poller::DEFAULT_POLL_TIMEOUT_SECS,
        "starting Telegram long-polling and OpenCode event loops"
    );

    tokio::join!(poll_loop(poller), event_runtime.run_loop());
    Ok(())
}

async fn poll_loop(mut poller: poller::Poller) {
    let mut backoff = INITIAL_BACKOFF;
    loop {
        match poller.poll_once().await {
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
                tokio::time::sleep(backoff).await;
                backoff = backoff.saturating_mul(2).min(MAX_BACKOFF);
            }
        }
    }
}
