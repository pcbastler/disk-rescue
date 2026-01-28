//! Disk Rescue - CLI Entry Point

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use std::path::PathBuf;
use std::time::Duration;
use tracing::{info, warn, Level};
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

use chunk::{ConcatOptions, MountOptions, StreamOptions};
use config::{Config, load_session_config};
use device::{DeviceInfo, SectorReader, detect_partitions, print_partition_table, PartitionDetectConfig};
use recovery::{
    InitOptions, RunOptions, VerifyOptions, init_session, run_recovery, print_run_summary,
    get_status, print_status, print_status_json, get_chunk_list, print_chunk_list,
    verify_chunks, print_verify_summary, load_session,
};
use report::{
    generate_report, write_html_report, write_json_report, write_text_report,
    print_report_summary, ReportOptions, ReportFormat,
};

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
        /// Overrides config.toml setting
        #[arg(long)]
        fill_byte: Option<String>,

        /// Read mode: direct, buffered, direct_sync
        /// Overrides config.toml setting
        #[arg(long)]
        read_mode: Option<String>,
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

/// Parse a hex string like "0x00" or "0xFF" into a u8
fn parse_fill_byte(s: &str) -> Result<u8> {
    let s = s.trim().to_lowercase();
    if let Some(hex) = s.strip_prefix("0x") {
        u8::from_str_radix(hex, 16).context("Invalid hex fill byte")
    } else {
        s.parse::<u8>().context("Invalid fill byte")
    }
}

/// Parse a size string like "1M", "4K", "1024" into bytes
fn parse_buffer_size(s: &str) -> Result<usize> {
    let s = s.trim().to_uppercase();
    if let Some(num) = s.strip_suffix("M") {
        let n: usize = num.parse().context("Invalid buffer size")?;
        Ok(n * 1024 * 1024)
    } else if let Some(num) = s.strip_suffix("K") {
        let n: usize = num.parse().context("Invalid buffer size")?;
        Ok(n * 1024)
    } else if let Some(num) = s.strip_suffix("G") {
        let n: usize = num.parse().context("Invalid buffer size")?;
        Ok(n * 1024 * 1024 * 1024)
    } else {
        s.parse::<usize>().context("Invalid buffer size")
    }
}

/// Resolve the session directory and load config
/// Returns (output_dir, optional_config)
fn resolve_session(directory: Option<PathBuf>) -> Result<(PathBuf, Option<Config>)> {
    let output_dir = match directory {
        Some(dir) => {
            if dir.is_absolute() {
                dir
            } else {
                std::env::current_dir()?.join(dir)
            }
        }
        None => std::env::current_dir()?,
    };

    // Check if this is a valid session directory
    let state_path = output_dir.join("state.json");
    if !state_path.exists() {
        bail!(
            "Not a recovery session directory: {:?}\n\
             No state.json found. Did you run 'disk-rescue init' first?",
            output_dir
        );
    }

    // Try to load session config
    let session_config = load_session_config(&output_dir)?;

    if session_config.is_some() {
        info!("Loaded configuration from {:?}", output_dir.join("config.toml"));
    }

    Ok((output_dir, session_config))
}

/// Get fill byte from CLI argument or config, with default fallback
fn get_fill_byte(cli_arg: Option<&str>, config: Option<&Config>) -> Result<u8> {
    if let Some(fill_str) = cli_arg {
        parse_fill_byte(fill_str)
    } else if let Some(cfg) = config {
        Ok(cfg.output.bad_sector_fill)
    } else {
        Ok(0x00)
    }
}

/// Get read mode from CLI argument or config, with default fallback
fn get_read_mode(cli_arg: Option<&str>, config: Option<&Config>) -> config::ReadMode {
    if let Some(mode_str) = cli_arg {
        match mode_str.to_lowercase().as_str() {
            "direct" => config::ReadMode::Direct,
            "buffered" => config::ReadMode::Buffered,
            "direct_sync" => config::ReadMode::DirectSync,
            _ => config::ReadMode::Direct,
        }
    } else if let Some(cfg) = config {
        cfg.device.read_mode
    } else {
        config::ReadMode::Direct
    }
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
            start_sector,
            end_sector,
            partition,
            read_mode,
            usb_hub,
            usb_port,
            no_power_control: _,
        } => {
            info!("Initializing recovery session");

            let read_mode_enum = match read_mode.as_str() {
                "direct" => config::ReadMode::Direct,
                "buffered" => config::ReadMode::Buffered,
                "direct_sync" => config::ReadMode::DirectSync,
                _ => config::ReadMode::Direct,
            };

            // Determine sector range from partition if specified
            let (effective_start, effective_end) = if let Some(part_num) = partition {
                info!("Detecting partition table to find partition {}...", part_num);

                // Get device info for sector size
                let device_info = DeviceInfo::from_path(&device)
                    .context("Failed to get device information")?;
                let dev_sector_size = sector_size.unwrap_or(device_info.logical_sector_size);

                // Open device for partition detection
                let mut reader = SectorReader::new(&device, dev_sector_size, read_mode_enum.into());
                reader.open().context("Failed to open device for partition detection")?;

                let detect_config = PartitionDetectConfig::default();
                let table = detect_partitions(&mut reader, dev_sector_size, &detect_config)
                    .context("Failed to detect partitions")?;

                println!();
                print_partition_table(&table, dev_sector_size);
                println!();

                let (p_start, p_end) = table.get_partition(part_num)
                    .ok_or_else(|| anyhow::anyhow!("Partition {} not found", part_num))?;

                info!("Selected partition {}: sectors {}-{}", part_num, p_start, p_end);
                (p_start, Some(p_end))
            } else {
                (start_sector.unwrap_or(0), end_sector)
            };

            let options = InitOptions {
                device_path: device,
                output_dir: output.clone(),
                sector_size,
                sectors_per_chunk,
                start_sector: effective_start,
                end_sector: effective_end,
                read_mode: read_mode_enum,
                usb_hub,
                usb_port,
            };

            let result = init_session(options)?;

            println!();
            println!("Recovery session initialized successfully!");
            println!("=========================================");
            println!("Session ID:     {}", result.session_id);
            println!("Device:         {:?}", result.device_info.path);
            println!("Device type:    {:?}", result.device_info.device_type);
            println!("Device size:    {} bytes ({:.2} GB)",
                result.device_info.total_bytes,
                result.device_info.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0));
            println!("Sector size:    {} bytes", result.device_info.logical_sector_size);
            println!("Recovery range: sectors {}-{} ({} sectors)",
                result.start_sector, result.end_sector,
                result.end_sector - result.start_sector + 1);
            println!("Range size:     {:.2} GB",
                ((result.end_sector - result.start_sector + 1) * result.device_info.logical_sector_size as u64) as f64
                / (1024.0 * 1024.0 * 1024.0));
            println!("Total chunks:   {}", result.total_chunks);
            println!("Output dir:     {:?}", output);
            println!();
            println!("Next step: Run 'disk-rescue run' from {:?} to start recovery", output);
        }

        Commands::Run {
            directory,
            pass,
            chunk,
            from_chunk,
            to_chunk,
            reverse,
            dry_run,
            no_power_cycle,
            continue_on_error: _,
            fill_byte,
            read_mode,
        } => {
            // Resolve session directory and load config
            let (output_dir, session_config) = resolve_session(directory)?;

            info!("Starting recovery in {:?}", output_dir);

            // Get settings from CLI or config
            let fill_byte_value = get_fill_byte(fill_byte.as_deref(), session_config.as_ref())?;
            let read_mode_value = get_read_mode(read_mode.as_deref(), session_config.as_ref());

            // Get timing and recovery config from session config or use defaults
            let timing_config = session_config.as_ref()
                .map(|c| c.timing.clone())
                .unwrap_or_default();
            let recovery_config = session_config.as_ref()
                .map(|c| c.recovery.clone())
                .unwrap_or_default();

            // Get power config (can be disabled via CLI flag)
            let power_config = if no_power_cycle {
                None
            } else {
                session_config.as_ref().map(|c| c.power.clone())
            };

            let options = RunOptions {
                output_dir,
                pass,
                pass_config: None, // Use passes from config or defaults
                chunk,
                from_chunk,
                to_chunk,
                reverse,
                dry_run,
                read_mode: read_mode_value,
                skip_complete: true, // Always resume by default
                merge_strategy: recovery::MergeStrategy::KeepBest,
                fill_byte: fill_byte_value,
                timing: timing_config,
                recovery_config,
                power_config,
            };

            let result = run_recovery(options)?;
            print_run_summary(&result);
        }

        Commands::Status { directory, json, chunks: show_chunks } => {
            let (output_dir, _config) = resolve_session(directory)?;

            if show_chunks {
                let chunk_list = get_chunk_list(&output_dir)?;
                print_chunk_list(&chunk_list);
            } else {
                let status = get_status(&output_dir)?;
                if json {
                    print_status_json(&status)?;
                } else {
                    print_status(&status);
                }
            }
        }

        Commands::Verify { directory, chunk, fix } => {
            let (output_dir, _config) = resolve_session(directory)?;

            info!("Verifying chunks in {:?}", output_dir);

            let options = VerifyOptions {
                chunk,
                update_checksums: fix,
                show_progress: true,
            };

            let result = verify_chunks(&output_dir, options)?;
            print_verify_summary(&result);
        }

        Commands::Finalize {
            directory,
            output,
            fill_byte,
            sparse,
            verify,
            force,
        } => {
            let (output_dir, session_config) = resolve_session(directory)?;

            info!("Finalizing recovery in {:?}", output_dir);

            let fill_byte = get_fill_byte(fill_byte.as_deref(), session_config.as_ref())?;

            let options = chunk::FinalizeOptions {
                fill_byte,
                sparse,
                verify,
                show_progress: true,
                force,
            };

            let result = chunk::finalize(&output_dir, &output, options)?;
            chunk::print_finalize_summary(&result, &output);
        }

        Commands::Report {
            directory,
            output,
            format,
            include_timeline,
        } => {
            let (output_dir, _config) = resolve_session(directory)?;

            info!("Generating report for {:?}", output_dir);

            let report_format = match format.to_lowercase().as_str() {
                "json" => ReportFormat::Json,
                "text" | "txt" => ReportFormat::Text,
                _ => ReportFormat::Html,
            };

            let options = ReportOptions {
                include_timeline,
                format: report_format,
            };

            let report = generate_report(&output_dir, options)?;

            // Determine output path
            let output_path = output.unwrap_or_else(|| {
                let ext = match report_format {
                    ReportFormat::Html => "html",
                    ReportFormat::Json => "json",
                    ReportFormat::Text => "txt",
                };
                let timestamp = chrono::Utc::now().format("%Y%m%d_%H%M%S");
                output_dir.join("reports").join(format!("report_{}.{}", timestamp, ext))
            });

            // Create reports directory if needed
            if let Some(parent) = output_path.parent() {
                std::fs::create_dir_all(parent)?;
            }

            // Write report
            match report_format {
                ReportFormat::Html => write_html_report(&report, &output_path)?,
                ReportFormat::Json => write_json_report(&report, &output_path)?,
                ReportFormat::Text => write_text_report(&report, &output_path)?,
            }

            print_report_summary(&report, &output_path);
        }

        Commands::Info { directory, device } => {
            // Determine device path: from --device or from session state
            let device_path = if let Some(dev) = device {
                dev
            } else {
                // Try to get device from session directory
                let output_dir = match directory {
                    Some(dir) => {
                        if dir.is_absolute() { dir } else { std::env::current_dir()?.join(dir) }
                    }
                    None => std::env::current_dir()?,
                };

                let state_path = output_dir.join("state.json");
                if state_path.exists() {
                    let state = recovery::RecoveryState::load(&state_path)
                        .context("Failed to load session state")?;
                    state.device_info
                        .map(|d| d.path)
                        .ok_or_else(|| anyhow::anyhow!(
                            "No device info in session. Use --device to specify device path."
                        ))?
                } else {
                    bail!("No --device specified and not in a session directory.\n\
                           Use --device /path/to/device or run from a session directory.");
                }
            };

            let info = DeviceInfo::from_path(&device_path)?;

            println!("Device Information");
            println!("==================");
            println!("Path:              {:?}", info.path);
            println!("Type:              {:?}", info.device_type);
            println!("Model:             {}", info.model.as_deref().unwrap_or("-"));
            println!("Serial:            {}", info.serial.as_deref().unwrap_or("-"));
            println!("Firmware:          {}", info.firmware.as_deref().unwrap_or("-"));
            println!();
            println!("Size:              {} bytes ({:.2} GB)",
                info.total_bytes,
                info.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0));
            println!("Total Sectors:     {}", info.total_sectors);
            println!("Logical Sector:    {} bytes", info.logical_sector_size);
            println!("Physical Sector:   {} bytes", info.physical_sector_size);
            if let Some(rpm) = info.rotation_rate {
                if rpm == 0 {
                    println!("Rotation:          SSD (non-rotational)");
                } else {
                    println!("Rotation:          {} RPM", rpm);
                }
            }
        }

        Commands::Partitions { directory, device, timeout, attempts } => {
            // Determine device path: from --device or from session state
            let device_path = if let Some(dev) = device {
                dev
            } else {
                // Try to get device from session directory
                let output_dir = match directory {
                    Some(dir) => {
                        if dir.is_absolute() { dir } else { std::env::current_dir()?.join(dir) }
                    }
                    None => std::env::current_dir()?,
                };

                let state_path = output_dir.join("state.json");
                if state_path.exists() {
                    let state = recovery::RecoveryState::load(&state_path)
                        .context("Failed to load session state")?;
                    state.device_info
                        .map(|d| d.path)
                        .ok_or_else(|| anyhow::anyhow!(
                            "No device info in session. Use --device to specify device path."
                        ))?
                } else {
                    bail!("No --device specified and not in a session directory.\n\
                           Use --device /path/to/device or run from a session directory.");
                }
            };

            info!("Detecting partitions on {:?}", device_path);

            let device_info = DeviceInfo::from_path(&device_path)
                .context("Failed to get device information")?;

            println!("Device: {:?}", device_path);
            println!("Size:   {:.2} GB ({} sectors)",
                device_info.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
                device_info.total_sectors);
            println!();

            let mut reader = SectorReader::new(
                &device_path,
                device_info.logical_sector_size,
                config::ReadMode::Direct.into(),
            );
            reader.open().context("Failed to open device")?;

            let detect_config = PartitionDetectConfig {
                read_timeout: Duration::from_secs(timeout),
                read_attempts: attempts,
                retry_delay: Duration::from_millis(100),
            };

            let table = detect_partitions(&mut reader, device_info.logical_sector_size, &detect_config)
                .context("Failed to detect partitions")?;

            print_partition_table(&table, device_info.logical_sector_size);
        }

        Commands::Concat {
            directory,
            output,
            fill_byte,
            fill_pattern,
            strict,
            no_progress,
            force,
            fill_gaps,
            region,
        } => {
            let (output_dir, session_config) = resolve_session(directory)?;

            info!("Concatenating chunks from {:?}", output_dir);

            let fill_byte = get_fill_byte(fill_byte.as_deref(), session_config.as_ref())?;

            // Determine gap strategy
            let gap_strategy = if let Some(n) = region {
                chunk::GapStrategy::Region(n)
            } else if fill_gaps {
                chunk::GapStrategy::Fill
            } else {
                chunk::GapStrategy::Error
            };

            let options = ConcatOptions {
                fill_byte,
                fill_pattern,
                strict,
                show_progress: !no_progress,
                force,
                gap_strategy,
                ..Default::default()
            };

            let result = chunk::concat(&output_dir, &output, options)?;
            chunk::print_concat_summary(&result, &output);
        }

        Commands::Stream {
            directory,
            fill_byte,
            fill_pattern,
            strict,
            progress,
            buffer_size,
            force,
        } => {
            let (output_dir, session_config) = resolve_session(directory)?;

            let fill_byte = get_fill_byte(fill_byte.as_deref(), session_config.as_ref())?;
            let buffer_size = parse_buffer_size(&buffer_size)?;

            let options = StreamOptions {
                fill_byte,
                fill_pattern,
                strict,
                show_progress: progress,
                buffer_size,
                force,
            };

            let result = chunk::stream(&output_dir, options)?;

            if progress {
                eprintln!("Streamed {} bytes from {} chunks",
                    result.bytes_written,
                    result.chunks_processed);
            }
        }

        Commands::Mount {
            directory,
            mountpoint,
            fill_byte,
            fill_pattern,
            filename,
            foreground,
            cache_size_mb,
        } => {
            let (output_dir, session_config) = resolve_session(directory)?;

            info!("Mounting FUSE filesystem for {:?}", output_dir);

            let fill_byte = get_fill_byte(fill_byte.as_deref(), session_config.as_ref())?;

            let options = MountOptions {
                fill_byte,
                fill_pattern,
                filename,
                foreground,
                cache_size_mb,
            };

            chunk::mount(&output_dir, &mountpoint, options)?;
        }
    }

    Ok(())
}
