//! Core recovery execution
//!
//! Reads sectors from the source device and writes chunk files.
//! Supports multi-pass recovery with additive-only updates.

use anyhow::{Context, Result};
use chrono::Utc;
use indicatif::{ProgressBar, ProgressStyle};
use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use tracing::{debug, error, info, warn};

use crate::chunk::ChunkStatus;
use crate::config::{PassConfig, ReadMode, TimingConfig, RecoveryConfig, PowerConfig};
use crate::device::SectorReader;
use crate::logging::{ForensicEvent, ForensicLogger, SessionOutcome};
use crate::power::PowerController;
use crate::recovery::{
    load_session, RecoveryStats,
    PassHistory, PassRun, MergeStrategy,
    default_passes, load_or_create_chunk_meta,
    VariantStore, ThrottleController,
};
use crate::recovery::chunk_processor::{
    ProcessContext, ProcessOptions, process_chunk,
};
use crate::recovery::chunk_selection::{
    SelectionOptions, select_chunks_for_pass,
};
use crate::recovery::status::{print_chunk_map_live, LiveMapState};

/// Options for running recovery
pub struct RunOptions {
    /// Output directory (containing state.json)
    pub output_dir: PathBuf,
    /// Specific pass to run (None = auto-select next)
    pub pass: Option<u8>,
    /// Custom pass configuration
    pub pass_config: Option<PassConfig>,
    /// Specific chunk to process (None = all pending)
    pub chunk: Option<u32>,
    /// Start from this chunk
    pub from_chunk: Option<u32>,
    /// End at this chunk
    pub to_chunk: Option<u32>,
    /// Process in reverse order
    pub reverse: bool,
    /// Dry run (don't write data)
    pub dry_run: bool,
    /// Read mode
    pub read_mode: ReadMode,
    /// Skip already complete chunks (resume mode)
    pub skip_complete: bool,
    /// Merge strategy for chunk data
    pub merge_strategy: MergeStrategy,
    /// Fill byte for unreadable sectors (default: 0x00)
    pub fill_byte: u8,
    /// Timing configuration (timeouts)
    pub timing: TimingConfig,
    /// Recovery configuration (consistency checking)
    pub recovery_config: RecoveryConfig,
    /// Power cycling configuration (optional)
    pub power_config: Option<PowerConfig>,
    /// Show live 2D chunk map during recovery
    pub show_map: bool,
}

/// Result of a recovery run
#[derive(Debug)]
pub struct RunResult {
    /// Pass number that was run
    pub pass_number: u8,
    /// Pass name
    pub pass_name: String,
    pub chunks_processed: u32,
    pub chunks_complete: u32,
    pub chunks_partial: u32,
    pub chunks_failed: u32,
    /// Chunks improved (went from worse to better status)
    pub chunks_improved: u32,
    pub sectors_read: u64,
    pub sectors_failed: u64,
    pub bytes_written: u64,
    pub duration: std::time::Duration,
    /// Per-chunk status after this run
    pub chunk_results: HashMap<u32, ChunkStatus>,
}

/// Run the recovery process
pub fn run_recovery(options: RunOptions) -> Result<RunResult> {
    // Load session state
    let state = load_session(&options.output_dir)
        .context("Failed to load recovery session. Did you run 'init' first?")?;

    info!("Resuming session: {}", state.session_id);
    info!("Device: {:?}", state.device_info.as_ref().map(|d| &d.path));

    // Load or create pass history
    let history_path = options.output_dir.join("pass_history.json");
    let mut pass_history = PassHistory::load_or_create(&history_path)
        .context("Failed to load pass history")?;

    // Determine which pass to run
    let (pass_number, pass_config) = determine_pass(&options, &pass_history);
    info!("Running pass {}: {}", pass_number, pass_config.name);

    // Set up forensic logging
    let mut logger = setup_forensic_logging(&options.output_dir, &state, pass_number, &pass_config)?;

    // Get device path from state
    let device_path = state
        .device_info
        .as_ref()
        .map(|d| d.path.clone())
        .ok_or_else(|| anyhow::anyhow!("No device info in state"))?;

    // Open sector reader
    let mut reader = SectorReader::new(&device_path, state.sector_size, options.read_mode);
    reader.open().context("Failed to open device")?;

    // Initialize throttle controller
    let mut throttle = ThrottleController::new(&options.timing);
    log_throttle_config(&throttle, &options.timing);

    // Initialize power controller
    let mut power_controller = setup_power_controller(&options.power_config, &device_path);

    // Determine which chunks to process
    let chunks_dir = options.output_dir.join("chunks");
    let meta_dir = options.output_dir.join("meta");
    let selection_opts = SelectionOptions::new(
        options.chunk,
        options.from_chunk,
        options.to_chunk,
        options.reverse,
        options.skip_complete,
    );

    let chunks_to_process = select_chunks_for_pass(
        &state,
        &selection_opts,
        &pass_config,
        &meta_dir,
        &chunks_dir,
    )?;

    if chunks_to_process.is_empty() {
        return handle_empty_run(&mut logger, &state, pass_number, &pass_config);
    }

    info!("Processing {} chunks in pass {}", chunks_to_process.len(), pass_number);

    // Initialize variant store if needed
    let mut variant_store = setup_variant_store(&options, &pass_config);

    // Set up progress bar
    let progress = setup_progress_bar(chunks_to_process.len(), pass_number);

    // Create process options
    let process_options = ProcessOptions {
        pass_number,
        merge_strategy: options.merge_strategy,
        fill_byte: options.fill_byte,
        timing: options.timing.clone(),
        recovery_config: options.recovery_config.clone(),
        consistency_check: pass_config.consistency_check,
        power_cycle_on_error: pass_config.power_cycle_on_error,
        dry_run: options.dry_run,
    };

    // Get chunks_per_directory from config
    let chunks_per_directory = state
        .config_snapshot
        .as_ref()
        .map(|c| c.output.chunks_per_directory)
        .unwrap_or(0);

    let start_time = Instant::now();
    let mut result = RunResult {
        pass_number,
        pass_name: pass_config.name.clone(),
        chunks_processed: 0,
        chunks_complete: 0,
        chunks_partial: 0,
        chunks_failed: 0,
        chunks_improved: 0,
        sectors_read: 0,
        sectors_failed: 0,
        bytes_written: 0,
        duration: std::time::Duration::ZERO,
        chunk_results: HashMap::new(),
    };

    // Animation frame counter for map mode
    let mut animation_frame: usize = 0;

    // In-memory chunk status tracking for fast map updates
    let mut chunk_statuses: Vec<ChunkStatus> = vec![ChunkStatus::Pending; state.total_chunks as usize];

    // Load existing statuses from metadata
    if options.show_map {
        for chunk_id in 0..state.total_chunks {
            let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
            if meta_path.exists() {
                if let Ok(content) = fs::read_to_string(&meta_path) {
                    if let Ok(meta) = serde_json::from_str::<crate::chunk::ChunkMeta>(&content) {
                        chunk_statuses[chunk_id as usize] = meta.status;
                    }
                }
            }
        }
    }

    // Get device name for display
    let device_name = state
        .device_info
        .as_ref()
        .map(|d| d.path.to_string_lossy().to_string())
        .unwrap_or_else(|| "Unknown".to_string());

    // Initialize map state for incremental updates
    let mut map_state = LiveMapState::with_statuses(state.total_chunks, &chunk_statuses);

    // Main processing loop
    for chunk_id in chunks_to_process {
        // Update display based on mode
        if options.show_map {
            let live_progress = crate::recovery::status::LiveProgress {
                chunks_processed: result.chunks_processed,
                chunks_complete: result.chunks_complete,
                chunks_partial: result.chunks_partial,
                chunks_failed: result.chunks_failed,
                total_chunks: state.total_chunks,
                sectors_read: result.sectors_read,
                sectors_failed: result.sectors_failed,
                total_sectors: state.total_sectors,
                bytes_written: result.bytes_written,
                total_bytes: state.total_sectors * state.sector_size as u64,
                elapsed_secs: start_time.elapsed().as_secs_f64(),
            };
            if let Err(e) = print_chunk_map_live(
                state.total_chunks,
                &chunk_statuses,
                &device_name,
                Some(chunk_id),
                animation_frame,
                &live_progress,
                &mut map_state,
            ) {
                warn!("Failed to update map display: {}", e);
            }
            animation_frame = animation_frame.wrapping_add(1);
        } else {
            let msg = format_progress_message(
                pass_number,
                chunk_id,
                start_time.elapsed().as_secs_f64(),
                result.chunks_processed,
                result.sectors_read,
                result.bytes_written,
                result.chunks_partial,
                result.chunks_failed,
            );
            progress.set_message(msg);
        }

        // Calculate sector range for metadata loading
        let chunk_offset = chunk_id as u64 * state.sectors_per_chunk;
        let chunk_end_offset = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
            .min(state.total_sectors.saturating_sub(1));
        let start_sector = state.start_sector + chunk_offset;
        let end_sector = state.start_sector + chunk_end_offset;

        // Load existing metadata
        let existing_meta = load_or_create_chunk_meta(chunk_id, start_sector, end_sector, &meta_dir)?;
        let previous_status = existing_meta.status;

        // Log chunk start
        logger.log(ForensicEvent::ChunkStart {
            chunk_id,
            start_sector,
            end_sector,
            timestamp: Utc::now(),
        })?;

        let chunk_start_time = Instant::now();
        throttle.before_chunk();

        // Create process context
        let mut ctx = ProcessContext {
            reader: &mut reader,
            logger: &mut logger,
            throttle: &mut throttle,
            power_controller: &mut power_controller,
            variant_store: &mut variant_store,
            sector_size: state.sector_size,
            sectors_per_chunk: state.sectors_per_chunk,
            start_sector: state.start_sector,
            total_sectors: state.total_sectors,
            chunks_per_directory,
        };

        // Process chunk
        match process_chunk(
            chunk_id,
            &mut ctx,
            &process_options,
            &existing_meta,
            &chunks_dir,
            &meta_dir,
        ) {
            Ok(chunk_result) => {
                update_result_from_chunk(&mut result, chunk_id, previous_status, &chunk_result);

                // Update in-memory status for map display
                if options.show_map {
                    chunk_statuses[chunk_id as usize] = chunk_result.status;
                }

                logger.log(ForensicEvent::ChunkComplete {
                    chunk_id,
                    status: chunk_result.status.clone(),
                    checksum: chunk_result.checksum.clone(),
                    duration_ms: chunk_start_time.elapsed().as_millis() as u64,
                    timestamp: Utc::now(),
                })?;

                throttle.after_chunk(chunk_result.bytes_written);
            }
            Err(e) => {
                error!("Failed to process chunk {}: {}", chunk_id, e);
                result.chunk_results.insert(chunk_id, ChunkStatus::Failed);
                result.chunks_failed += 1;
                result.chunks_processed += 1;

                // Update in-memory status for map display
                if options.show_map {
                    chunk_statuses[chunk_id as usize] = ChunkStatus::Failed;
                }

                logger.log(ForensicEvent::ChunkComplete {
                    chunk_id,
                    status: ChunkStatus::Failed,
                    checksum: None,
                    duration_ms: chunk_start_time.elapsed().as_millis() as u64,
                    timestamp: Utc::now(),
                })?;

                throttle.after_chunk(0);
            }
        }

        if !options.show_map {
            progress.inc(1);
        }
    }

    if options.show_map {
        // Final map update
        let live_progress = crate::recovery::status::LiveProgress {
            chunks_processed: result.chunks_processed,
            chunks_complete: result.chunks_complete,
            chunks_partial: result.chunks_partial,
            chunks_failed: result.chunks_failed,
            total_chunks: state.total_chunks,
            sectors_read: result.sectors_read,
            sectors_failed: result.sectors_failed,
            total_sectors: state.total_sectors,
            bytes_written: result.bytes_written,
            total_bytes: state.total_sectors * state.sector_size as u64,
            elapsed_secs: start_time.elapsed().as_secs_f64(),
        };
        let _ = print_chunk_map_live(
            state.total_chunks,
            &chunk_statuses,
            &device_name,
            None,
            0,
            &live_progress,
            &mut map_state,
        );
        println!("\n{}Recovery complete!{}", "\x1b[32m", "\x1b[0m");
    } else {
        progress.finish_with_message("Complete");
    }
    result.duration = start_time.elapsed();

    // Finalize and log results
    finalize_run(
        &mut variant_store,
        &throttle,
        &mut logger,
        &mut pass_history,
        &history_path,
        &state,
        &pass_config,
        &result,
    )?;

    Ok(result)
}

/// Determine which pass to run
fn determine_pass(options: &RunOptions, pass_history: &PassHistory) -> (u8, PassConfig) {
    let passes = default_passes();

    if let Some(pass_num) = options.pass {
        let config = if let Some(ref custom) = options.pass_config {
            custom.clone()
        } else if pass_num as usize <= passes.len() {
            passes[pass_num as usize - 1].clone()
        } else {
            passes.last().unwrap().clone()
        };
        (pass_num, config)
    } else {
        let next = pass_history.next_pass_number();
        let config = if next as usize <= passes.len() {
            passes[next as usize - 1].clone()
        } else {
            passes[2].clone() // "Aggressive" pass
        };
        (next, config)
    }
}

/// Set up forensic logging
fn setup_forensic_logging(
    output_dir: &PathBuf,
    state: &crate::recovery::RecoveryState,
    pass_number: u8,
    pass_config: &PassConfig,
) -> Result<ForensicLogger> {
    let logs_dir = output_dir.join("logs");
    fs::create_dir_all(&logs_dir).ok();
    let log_path = logs_dir.join("forensic.jsonl");
    let mut logger = ForensicLogger::new(&log_path)
        .context("Failed to create forensic logger")?;

    if let Some(ref config) = state.config_snapshot {
        logger.log(ForensicEvent::SessionStart {
            session_id: state.session_id,
            config: Box::new(config.clone()),
            device_info: state.device_info.clone(),
            timestamp: Utc::now(),
        })?;
    }

    logger.log(ForensicEvent::PassStart {
        pass_number,
        pass_name: pass_config.name.clone(),
        chunks_to_process: 0,
        timestamp: Utc::now(),
    })?;

    Ok(logger)
}

/// Log throttle configuration
fn log_throttle_config(throttle: &ThrottleController, timing: &TimingConfig) {
    if throttle.is_enabled() {
        info!(
            "Throttling enabled: sector_delay={}us, chunk_delay={}ms, max_speed={}MB/s, adaptive={}",
            timing.sector_delay_us,
            timing.chunk_delay_ms,
            timing.max_read_speed_mbps,
            timing.adaptive_throttle
        );
    }
}

/// Set up power controller if configured
fn setup_power_controller(
    power_config: &Option<PowerConfig>,
    device_path: &std::path::Path,
) -> Option<PowerController> {
    let config = power_config.as_ref()?;

    if !config.enabled || config.usb_hub.is_empty() {
        debug!("Power cycling not configured");
        return None;
    }

    match PowerController::check_uhubctl() {
        Ok(true) => {
            let controller = PowerController::new(&config.usb_hub, config.usb_port)
                .with_device_path(device_path)
                .with_power_off_duration(Duration::from_millis(config.power_off_ms))
                .with_settle_duration(Duration::from_millis(config.power_on_wait_ms))
                .with_device_timeout(Duration::from_millis(config.device_timeout_ms))
                .with_min_cycle_interval(Duration::from_millis(config.min_cycle_interval_ms));
            info!(
                "Power cycling enabled: hub={}, port={}",
                config.usb_hub, config.usb_port
            );
            Some(controller)
        }
        Ok(false) => {
            warn!("uhubctl not found - power cycling disabled");
            None
        }
        Err(e) => {
            warn!("Failed to check uhubctl: {} - power cycling disabled", e);
            None
        }
    }
}

/// Set up variant store if needed
fn setup_variant_store(options: &RunOptions, pass_config: &PassConfig) -> Option<VariantStore> {
    if pass_config.consistency_check || options.recovery_config.save_variants {
        match VariantStore::open(&options.output_dir) {
            Ok(store) => Some(store),
            Err(e) => {
                warn!("Failed to open variant store: {}", e);
                None
            }
        }
    } else {
        None
    }
}

/// Set up progress bar
fn setup_progress_bar(total: usize, _pass_number: u8) -> ProgressBar {
    let progress = ProgressBar::new(total as u64);
    progress.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} ETA: {eta} | {msg}")
            .unwrap()
            .progress_chars("#>-"),
    );
    progress.set_message("starting...");
    progress
}

/// Format speed with adaptive units
fn format_speed(bytes_per_sec: f64) -> String {
    if bytes_per_sec >= 1_000_000_000.0 {
        format!("{:.1} GB/s", bytes_per_sec / 1_000_000_000.0)
    } else if bytes_per_sec >= 1_000_000.0 {
        format!("{:.1} MB/s", bytes_per_sec / 1_000_000.0)
    } else if bytes_per_sec >= 1_000.0 {
        format!("{:.1} KB/s", bytes_per_sec / 1_000.0)
    } else {
        format!("{:.0} B/s", bytes_per_sec)
    }
}

/// Format progress message with speeds and status counts
fn format_progress_message(
    pass_number: u8,
    chunk_id: u32,
    elapsed_secs: f64,
    chunks_done: u32,
    sectors_read: u64,
    bytes_written: u64,
    chunks_partial: u32,
    chunks_failed: u32,
) -> String {
    if elapsed_secs < 0.1 || chunks_done == 0 {
        return format!("Pass {} - Chunk {}", pass_number, chunk_id);
    }

    let chunks_per_sec = chunks_done as f64 / elapsed_secs;
    let sectors_per_sec = sectors_read as f64 / elapsed_secs;
    let bytes_per_sec = bytes_written as f64 / elapsed_secs;

    // Build status string only if there are issues
    let status = if chunks_partial > 0 || chunks_failed > 0 {
        format!(" | partial:{} failed:{}", chunks_partial, chunks_failed)
    } else {
        String::new()
    };

    format!(
        "{:.1} ch/s | {:.0} sec/s | {}{} | Pass {} #{}",
        chunks_per_sec,
        sectors_per_sec,
        format_speed(bytes_per_sec),
        status,
        pass_number,
        chunk_id
    )
}

/// Handle case where no chunks need processing
fn handle_empty_run(
    logger: &mut ForensicLogger,
    state: &crate::recovery::RecoveryState,
    pass_number: u8,
    pass_config: &PassConfig,
) -> Result<RunResult> {
    info!("No chunks to process for pass {}", pass_number);

    logger.log(ForensicEvent::PassEnd {
        pass_number,
        chunks_processed: 0,
        timestamp: Utc::now(),
    })?;

    logger.log(ForensicEvent::SessionEnd {
        session_id: state.session_id,
        stats: RecoveryStats::default(),
        outcome: SessionOutcome::Complete,
        timestamp: Utc::now(),
    })?;
    logger.flush()?;

    Ok(RunResult {
        pass_number,
        pass_name: pass_config.name.clone(),
        chunks_processed: 0,
        chunks_complete: 0,
        chunks_partial: 0,
        chunks_failed: 0,
        chunks_improved: 0,
        sectors_read: 0,
        sectors_failed: 0,
        bytes_written: 0,
        duration: std::time::Duration::ZERO,
        chunk_results: HashMap::new(),
    })
}

/// Update run result from chunk result
fn update_result_from_chunk(
    result: &mut RunResult,
    chunk_id: u32,
    previous_status: ChunkStatus,
    chunk_result: &crate::recovery::chunk_processor::ChunkProcessResult,
) {
    result.chunks_processed += 1;
    result.sectors_read += chunk_result.sectors_read;
    result.sectors_failed += chunk_result.sectors_failed;
    result.bytes_written += chunk_result.bytes_written;
    result.chunk_results.insert(chunk_id, chunk_result.status);

    if is_status_improved(previous_status, chunk_result.status) {
        result.chunks_improved += 1;
        debug!(
            "Chunk {} improved: {:?} -> {:?}",
            chunk_id, previous_status, chunk_result.status
        );
    }

    match chunk_result.status {
        ChunkStatus::Complete => result.chunks_complete += 1,
        ChunkStatus::Partial => result.chunks_partial += 1,
        ChunkStatus::Failed => result.chunks_failed += 1,
        _ => {}
    }
}

/// Check if status improved
fn is_status_improved(old: ChunkStatus, new: ChunkStatus) -> bool {
    match old {
        ChunkStatus::Complete => false,
        ChunkStatus::Partial => new == ChunkStatus::Complete,
        ChunkStatus::Failed => new == ChunkStatus::Complete || new == ChunkStatus::Partial,
        ChunkStatus::Pending => new == ChunkStatus::Complete || new == ChunkStatus::Partial,
        ChunkStatus::InProgress => new == ChunkStatus::Complete || new == ChunkStatus::Partial,
    }
}

/// Finalize run - save variant store, log stats, record pass
fn finalize_run(
    variant_store: &mut Option<VariantStore>,
    throttle: &ThrottleController,
    logger: &mut ForensicLogger,
    pass_history: &mut PassHistory,
    history_path: &std::path::Path,
    state: &crate::recovery::RecoveryState,
    pass_config: &PassConfig,
    result: &RunResult,
) -> Result<()> {
    // Save variant store
    if let Some(ref mut store) = variant_store {
        if let Err(e) = store.save_index() {
            warn!("Failed to save variant store index: {}", e);
        } else {
            let stats = store.statistics();
            if stats.total_sectors > 0 {
                info!(
                    "Variant store: {} sectors, {} total variants, {:.0}% avg confidence",
                    stats.total_sectors,
                    stats.total_variants,
                    stats.average_confidence * 100.0
                );
            }
        }
    }

    // Log throttle statistics
    if throttle.is_enabled() {
        let stats = throttle.stats();
        info!(
            "Throttle stats: multiplier={:.1}x, errors={}, successes={}, increases={}, decreases={}",
            stats.current_multiplier,
            stats.total_errors,
            stats.total_successes,
            stats.throttle_increases,
            stats.throttle_decreases
        );
    }

    // Log pass end
    logger.log(ForensicEvent::PassEnd {
        pass_number: result.pass_number,
        chunks_processed: result.chunks_processed,
        timestamp: Utc::now(),
    })?;

    // Record pass in history
    let pass_run = PassRun {
        pass_number: result.pass_number,
        pass_name: pass_config.name.clone(),
        config: pass_config.clone(),
        started_at: Utc::now() - chrono::Duration::milliseconds(result.duration.as_millis() as i64),
        completed_at: Utc::now(),
        duration_ms: result.duration.as_millis() as u64,
        chunks_processed: result.chunks_processed,
        chunks_completed: result.chunks_complete,
        sectors_recovered: result.sectors_read,
        sectors_failed: result.sectors_failed,
        power_cycles: 0,
        chunk_results: result.chunk_results.clone(),
    };
    pass_history.record_run(pass_run);
    pass_history.save(history_path)?;

    info!(
        "Pass {} complete: {} processed, {} complete, {} improved",
        result.pass_number, result.chunks_processed, result.chunks_complete, result.chunks_improved
    );

    // Determine session outcome
    let outcome = if result.chunks_failed == 0 && result.chunks_partial == 0 {
        SessionOutcome::Complete
    } else if result.chunks_complete > 0 {
        SessionOutcome::PartialSuccess
    } else {
        SessionOutcome::Error("All chunks failed".to_string())
    };

    // Log session end
    logger.log(ForensicEvent::SessionEnd {
        session_id: state.session_id,
        stats: RecoveryStats {
            chunks_complete: result.chunks_complete,
            chunks_partial: result.chunks_partial,
            chunks_failed: result.chunks_failed,
            sectors_read_ok: result.sectors_read,
            sectors_read_failed: result.sectors_failed,
            power_cycles: 0,
            total_time_ms: result.duration.as_millis() as u64,
        },
        outcome,
        timestamp: Utc::now(),
    })?;
    logger.flush()?;

    Ok(())
}

/// Print a summary of the recovery run
pub fn print_run_summary(result: &RunResult) {
    println!();
    println!("Pass {} ({}) complete!", result.pass_number, result.pass_name);
    println!("================================");
    println!("Duration:         {:?}", result.duration);
    println!("Chunks processed: {}", result.chunks_processed);
    println!("  Complete:       {}", result.chunks_complete);
    println!("  Partial:        {}", result.chunks_partial);
    println!("  Failed:         {}", result.chunks_failed);
    println!("  Improved:       {}", result.chunks_improved);
    println!("Sectors read:     {}", result.sectors_read);
    println!("Sectors failed:   {}", result.sectors_failed);
    println!("Bytes written:    {} ({:.2} MB)",
        result.bytes_written,
        result.bytes_written as f64 / (1024.0 * 1024.0));

    let speed = if result.duration.as_secs() > 0 {
        result.bytes_written as f64 / result.duration.as_secs_f64() / (1024.0 * 1024.0)
    } else {
        0.0
    };
    println!("Average speed:    {:.2} MB/s", speed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_status_improved() {
        assert!(is_status_improved(ChunkStatus::Failed, ChunkStatus::Complete));
        assert!(is_status_improved(ChunkStatus::Failed, ChunkStatus::Partial));
        assert!(is_status_improved(ChunkStatus::Partial, ChunkStatus::Complete));
        assert!(is_status_improved(ChunkStatus::Pending, ChunkStatus::Complete));

        assert!(!is_status_improved(ChunkStatus::Complete, ChunkStatus::Partial));
        assert!(!is_status_improved(ChunkStatus::Complete, ChunkStatus::Failed));
        assert!(!is_status_improved(ChunkStatus::Partial, ChunkStatus::Failed));
    }
}
