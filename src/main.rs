//! Disk Rescue - CLI Entry Point
//!
//! Sector-based recovery tool for failing storage devices.

use anyhow::Result;
use clap::Parser;

mod cli;
mod commands;
mod config;
mod device;
mod power;
mod chunk;
mod recovery;
mod logging;
mod report;
mod progress;
mod util;

#[tokio::main]
async fn main() -> Result<()> {
    let args = cli::Cli::parse();

    cli::setup_logging(args.verbose, args.quiet)?;

    commands::execute(args.command).await
}
