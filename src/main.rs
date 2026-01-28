//! Disk Rescue - CLI Entry Point

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use tracing::{info, Level};
use tracing_subscriber::FmtSubscriber;

mod config;
mod device;
mod power;
mod chunk;
mod recovery;
mod logging;
mod report;
mod progress;
mod util;

use config::Config;

#[derive(Parser)]
#[command(name = "disk-rescue")]
#[command(author = "Sebastian")]
#[command(version = "0.1.0")]
#[command(about = "Sector-based recovery tool for failing storage devices")]
#[command(long_about = r#"
Disk Rescue is a specialized tool for recovering data from storage devices 
with failing controllers. It uses a multi-pass approach with USB power-cycling 
to handle devices that hang or crash during read operations.

Features:
  - Multi-pass recovery with decreasing batch sizes
  - USB power-cycling for stuck controllers
  - Comprehensive forensic logging
  - HTML reports with sector heatmap
  - Configurable read modes (Direct I/O vs Buffered)
  - Chunk-based storage with full traceability
"#)]
struct Cli {
    /// Configuration file path
    #[arg(short, long, default_value = "config.toml")]
    config: PathBuf,

    /// Increase verbosity (-v, -vv, -vvv)
    #[arg(short, long, action = clap::ArgAction::Count)]
    verbose: u8,

    /// Suppress non-error output
    #[arg(short, long)]
    quiet: bool,

    /// Write logs to file
    #[arg(long)]
    log_file: Option<PathBuf>,

    /// Disable colored output
    #[arg(long)]
    no_color: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Initialize new recovery session
    Init {
        /// Block device path
        #[arg(short, long)]
        device: PathBuf,

        /// Output directory
        #[arg(short, long)]
        output: PathBuf,

        /// Sector size (auto-detected if not specified)
        #[arg(long)]
        sector_size: Option<u32>,

        /// Sectors per chunk
        #[arg(long, default_value = "200000")]
        sectors_per_chunk: u64,

        /// Read mode: direct, buffered, direct_sync
        #[arg(long, default_value = "direct")]
        read_mode: String,

        /// USB hub location for power control
        #[arg(long)]
        usb_hub: Option<String>,

        /// USB port number
        #[arg(long)]
        usb_port: Option<u8>,

        /// Disable USB power cycling
        #[arg(long)]
        no_power_control: bool,
    },

    /// Start or resume recovery
    Run {
        /// Run specific pass only (1-4)
        #[arg(long)]
        pass: Option<u8>,

        /// Process specific chunk only
        #[arg(long)]
        chunk: Option<u32>,

        /// Start from chunk ID
        #[arg(long)]
        from_chunk: Option<u32>,

        /// Stop at chunk ID
        #[arg(long)]
        to_chunk: Option<u32>,

        /// Process chunks in reverse order
        #[arg(long)]
        reverse: bool,

        /// Simulate without actual reads
        #[arg(long)]
        dry_run: bool,

        /// Disable power cycling (for testing)
        #[arg(long)]
        no_power_cycle: bool,

        /// Continue on fatal errors
        #[arg(long)]
        continue_on_error: bool,
    },

    /// Show current progress and statistics
    Status {
        /// Output as JSON
        #[arg(long)]
        json: bool,

        /// Show detailed chunk list
        #[arg(long)]
        chunks: bool,
    },

    /// Verify chunk integrity
    Verify {
        /// Verify specific chunk only
        #[arg(long)]
        chunk: Option<u32>,

        /// Fix corrupted metadata
        #[arg(long)]
        fix: bool,
    },

    /// Merge chunks into final disk image
    Finalize {
        /// Output image path
        #[arg(short, long, default_value = "image.raw")]
        output: PathBuf,

        /// Fill byte for bad sectors (hex, e.g., 0x00)
        #[arg(long, default_value = "0x00")]
        fill_byte: String,

        /// Create sparse file
        #[arg(long)]
        sparse: bool,

        /// Verify chunks before merging
        #[arg(long)]
        verify: bool,

        /// Keep chunks after merge
        #[arg(long)]
        keep_chunks: bool,
    },

    /// Generate HTML report with heatmap
    Report {
        /// Output HTML file
        #[arg(short, long)]
        output: Option<PathBuf>,

        /// Format: html, json, text
        #[arg(long, default_value = "html")]
        format: String,

        /// Include event timeline
        #[arg(long)]
        include_timeline: bool,
    },

    /// Show device information
    Info {
        /// Device path (uses config if not specified)
        #[arg(short, long)]
        device: Option<PathBuf>,
    },
}

fn setup_logging(verbose: u8, quiet: bool) -> Result<()> {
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

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    setup_logging(cli.verbose, cli.quiet)?;

    match cli.command {
        Commands::Init {
            device,
            output,
            sector_size,
            sectors_per_chunk,
            read_mode,
            usb_hub,
            usb_port,
            no_power_control,
        } => {
            info!("Initializing recovery session");
            info!("Device: {:?}", device);
            info!("Output: {:?}", output);
            info!("Sectors per chunk: {}", sectors_per_chunk);
            
            // TODO: Implement init command
            println!("Init command not yet implemented");
            println!("Device: {:?}", device);
            println!("Output: {:?}", output);
            println!("Sector size: {:?}", sector_size);
            println!("Sectors per chunk: {}", sectors_per_chunk);
            println!("Read mode: {}", read_mode);
            println!("USB hub: {:?}", usb_hub);
            println!("USB port: {:?}", usb_port);
            println!("Power control: {}", !no_power_control);
        }

        Commands::Run {
            pass,
            chunk,
            from_chunk,
            to_chunk,
            reverse,
            dry_run,
            no_power_cycle,
            continue_on_error,
        } => {
            info!("Starting recovery");
            
            // TODO: Implement run command
            println!("Run command not yet implemented");
            println!("Pass: {:?}", pass);
            println!("Chunk: {:?}", chunk);
            println!("From chunk: {:?}", from_chunk);
            println!("To chunk: {:?}", to_chunk);
            println!("Reverse: {}", reverse);
            println!("Dry run: {}", dry_run);
            println!("No power cycle: {}", no_power_cycle);
            println!("Continue on error: {}", continue_on_error);
        }

        Commands::Status { json, chunks } => {
            // TODO: Implement status command
            println!("Status command not yet implemented");
            println!("JSON: {}", json);
            println!("Show chunks: {}", chunks);
        }

        Commands::Verify { chunk, fix } => {
            // TODO: Implement verify command
            println!("Verify command not yet implemented");
            println!("Chunk: {:?}", chunk);
            println!("Fix: {}", fix);
        }

        Commands::Finalize {
            output,
            fill_byte,
            sparse,
            verify,
            keep_chunks,
        } => {
            // TODO: Implement finalize command
            println!("Finalize command not yet implemented");
            println!("Output: {:?}", output);
            println!("Fill byte: {}", fill_byte);
            println!("Sparse: {}", sparse);
            println!("Verify: {}", verify);
            println!("Keep chunks: {}", keep_chunks);
        }

        Commands::Report {
            output,
            format,
            include_timeline,
        } => {
            // TODO: Implement report command
            println!("Report command not yet implemented");
            println!("Output: {:?}", output);
            println!("Format: {}", format);
            println!("Include timeline: {}", include_timeline);
        }

        Commands::Info { device } => {
            let device_path = device.unwrap_or_else(|| PathBuf::from("/dev/sda"));
            
            // TODO: Implement info command
            println!("Info command not yet implemented");
            println!("Device: {:?}", device_path);
        }
    }

    Ok(())
}
