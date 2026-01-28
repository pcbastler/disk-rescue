//! CLI argument definitions
//!
//! All command-line argument structs and enums.

use clap::{Parser, Subcommand};
use std::path::PathBuf;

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
pub struct Cli {
    /// Configuration file path
    #[arg(short, long, default_value = "config.toml")]
    pub config: PathBuf,

    /// Increase verbosity (-v, -vv, -vvv)
    #[arg(short, long, action = clap::ArgAction::Count)]
    pub verbose: u8,

    /// Suppress non-error output
    #[arg(short, long)]
    pub quiet: bool,

    /// Write logs to file
    #[arg(long)]
    pub log_file: Option<PathBuf>,

    /// Disable colored output
    #[arg(long)]
    pub no_color: bool,

    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand)]
pub enum Commands {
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

        /// First sector to recover (default: 0)
        #[arg(long)]
        start_sector: Option<u64>,

        /// Last sector to recover (default: last sector of device)
        #[arg(long)]
        end_sector: Option<u64>,

        /// Recover specific partition (1-based index, overrides start/end sector)
        #[arg(long)]
        partition: Option<u32>,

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
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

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

        /// Fill byte for unreadable sectors (hex, e.g., 0x00 or 0xDE)
        #[arg(long)]
        fill_byte: Option<String>,

        /// Read mode: direct, buffered, direct_sync
        #[arg(long)]
        read_mode: Option<String>,

        /// Show live 2D chunk map during recovery
        #[arg(long)]
        map: bool,
    },

    /// Show current progress and statistics
    Status {
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Output as JSON
        #[arg(long)]
        json: bool,

        /// Show detailed chunk list
        #[arg(long)]
        chunks: bool,

        /// Show 2D chunk map visualization
        #[arg(long)]
        map: bool,
    },

    /// Verify chunk integrity
    Verify {
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Verify specific chunk only
        #[arg(long)]
        chunk: Option<u32>,

        /// Fix corrupted metadata
        #[arg(long)]
        fix: bool,
    },

    /// Merge chunks into final disk image
    Finalize {
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Output image path
        #[arg(short, long, default_value = "image.raw")]
        output: PathBuf,

        /// Fill byte for bad sectors (hex, e.g., 0x00)
        #[arg(long)]
        fill_byte: Option<String>,

        /// Create sparse file
        #[arg(long)]
        sparse: bool,

        /// Verify chunks before merging
        #[arg(long)]
        verify: bool,

        /// Skip confirmation prompt for partial disk recovery
        #[arg(long, short = 'f')]
        force: bool,
    },

    /// Generate HTML report with heatmap
    Report {
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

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
        /// Recovery session directory (uses device from session if no --device given)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Device path (optional if in session directory)
        #[arg(short, long)]
        device: Option<PathBuf>,
    },

    /// List partitions on a device
    Partitions {
        /// Recovery session directory (uses device from session if no --device given)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Device path (optional if in session directory)
        #[arg(short, long)]
        device: Option<PathBuf>,

        /// Read timeout in seconds
        #[arg(long, default_value = "10")]
        timeout: u64,

        /// Number of read attempts per sector
        #[arg(long, default_value = "3")]
        attempts: u32,
    },

    /// Concatenate chunks into a single raw image file
    Concat {
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Output image path
        #[arg(short, long, default_value = "image.raw")]
        output: PathBuf,

        /// Fill byte for failed/missing sectors (hex, e.g., 0x00)
        #[arg(long)]
        fill_byte: Option<String>,

        /// Fill with 0xDEADBEEF pattern instead of fill byte
        #[arg(long)]
        fill_pattern: bool,

        /// Error on missing chunks instead of filling
        #[arg(long)]
        strict: bool,

        /// Hide progress bar
        #[arg(long)]
        no_progress: bool,

        /// Skip confirmation prompt for partial disk recovery
        #[arg(long, short = 'f')]
        force: bool,

        /// Fill gaps between non-contiguous regions with fill byte
        #[arg(long)]
        fill_gaps: bool,

        /// Output only specific region (1, 2, 3, ...) when gaps exist
        #[arg(long)]
        region: Option<u32>,
    },

    /// Stream chunks to stdout for piping to compression/network/dd
    Stream {
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Fill byte for failed/missing sectors (hex, e.g., 0x00)
        #[arg(long)]
        fill_byte: Option<String>,

        /// Fill with 0xDEADBEEF pattern instead of fill byte
        #[arg(long)]
        fill_pattern: bool,

        /// Error on missing chunks instead of filling
        #[arg(long)]
        strict: bool,

        /// Write progress to stderr
        #[arg(long)]
        progress: bool,

        /// Buffer size for output (e.g., 1M, 4K)
        #[arg(long, default_value = "1M")]
        buffer_size: String,

        /// Skip warning for partial disk recovery
        #[arg(long, short = 'f')]
        force: bool,
    },

    /// Mount chunks as a FUSE filesystem (requires --features fuse)
    Mount {
        /// Recovery session directory (default: current directory)
        #[arg(value_name = "DIRECTORY")]
        directory: Option<PathBuf>,

        /// Mount point directory (required)
        #[arg(short, long)]
        mountpoint: PathBuf,

        /// Fill byte for failed/missing sectors (hex, e.g., 0x00)
        #[arg(long)]
        fill_byte: Option<String>,

        /// Fill with 0xDEADBEEF pattern instead of fill byte
        #[arg(long)]
        fill_pattern: bool,

        /// Virtual file name in the mount
        #[arg(long, default_value = "disk.img")]
        filename: String,

        /// Run in foreground (don't daemonize)
        #[arg(long)]
        foreground: bool,

        /// Cache size for chunk data in MB
        #[arg(long, default_value = "64")]
        cache_size_mb: usize,
    },
}
