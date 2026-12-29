#![forbid(unsafe_code)]

//! Daemon composition root for GhostLink.
//!
//! Phase 1.1 provides fail-fast configuration loading, redacted structured
//! logging, and the CLI entrypoint. The Telegram/OpenCode runtime loop lands
//! in later phases.

mod config;
mod logging;

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use crate::config::Config;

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

    /// Validate the configuration and exit without starting the daemon.
    #[arg(long)]
    check_config: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    if let Err(error) = logging::init_logging() {
        eprintln!("failed to initialize logging: {error}");
        return ExitCode::FAILURE;
    }

    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            tracing::error!(error = %error, "failed to load configuration");
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<(), config::ConfigError> {
    let config = Config::load(&cli.config)?;
    logging::log_loaded_config(&config);
    tracing::info!("configuration is valid");

    if cli.check_config {
        return Ok(());
    }

    tracing::warn!("daemon runtime loop is not implemented yet (Phase 2+); exiting");
    Ok(())
}
