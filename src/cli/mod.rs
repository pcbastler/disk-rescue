//! Command-line interface
//!
//! CLI argument parsing, helpers, and session management.

mod args;
mod helpers;

pub use args::{Cli, Commands};
pub use helpers::{
    SessionContext,
    load_session,
    try_load_session,
    resolve_device,
    resolve_directory,
    parse_fill_byte,
    get_fill_byte,
    parse_size,
    parse_read_mode,
    get_read_mode,
};

use anyhow::{Context, Result};
use tracing::Level;
use tracing_subscriber::FmtSubscriber;

/// Set up logging based on verbosity level
pub fn setup_logging(verbose: u8, quiet: bool) -> Result<()> {
    let level = if quiet {
        Level::ERROR
    } else {
        match verbose {
            0 => Level::INFO,
            1 => Level::DEBUG,
            _ => Level::TRACE,
        }
    };

    let subscriber = FmtSubscriber::builder()
        .with_max_level(level)
        .with_target(false)
        .with_thread_ids(false)
        .with_file(verbose >= 2)
        .with_line_number(verbose >= 2)
        .finish();

    tracing::subscriber::set_global_default(subscriber)
        .context("Failed to set up logging")?;

    Ok(())
}
