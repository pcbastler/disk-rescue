//! Core recovery execution
//!
//! Reads sectors from the source device and writes chunk files.
//! Supports multi-pass recovery with additive-only updates.

use anyhow::{bail, Context, Result};
use chrono::Utc;
use indicatif::{ProgressBar, ProgressStyle};
use sha2::{Sha256, Digest};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tracing::{debug, error, info, warn};

use crate::chunk::{ChunkMeta, ChunkStatus, UncertainSector, chunk_relative_path};
use crate::config::{PassConfig, ReadMode, TimingConfig, RecoveryConfig, PowerConfig};
use crate::device::{SectorReader, SectorReadResult};
use crate::logging::{ForensicEvent, ForensicLogger, SessionOutcome};
use crate::power::{PowerController, PowerCycleReason};
use crate::recovery::{
    load_session, RecoveryState, RecoveryStats,
    PassHistory, PassRun, ChunkSelector, MergeStrategy,
    default_passes, merge_chunk_data, merge_chunk_meta,
    load_or_create_chunk_meta, save_chunk_meta,
    VariantStore, ThrottleController,
};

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
    let passes = default_passes();
    let (pass_number, pass_config) = if let Some(pass_num) = options.pass {
        // Explicit pass number
        let config = if let Some(ref custom) = options.pass_config {
            custom.clone()
        } else if pass_num as usize <= passes.len() {
            passes[pass_num as usize - 1].clone()
        } else {
            passes.last().unwrap().clone()
        };
        (pass_num, config)
    } else {
        // Auto-select next pass
        let next = pass_history.next_pass_number();
        let config = if next as usize <= passes.len() {
            passes[next as usize - 1].clone()
        } else {
            // Beyond defined passes, use aggressive config
            passes[2].clone() // "Aggressive" pass
        };
        (next, config)
    };

    info!("Running pass {}: {}", pass_number, pass_config.name);

    // Set up forensic logging
    let logs_dir = options.output_dir.join("logs");
    fs::create_dir_all(&logs_dir).ok();
    let log_path = logs_dir.join("forensic.jsonl");
    let mut logger = ForensicLogger::new(&log_path)
        .context("Failed to create forensic logger")?;

    // Log session start
    if let Some(ref config) = state.config_snapshot {
        logger.log(ForensicEvent::SessionStart {
            session_id: state.session_id,
            config: Box::new(config.clone()),
            device_info: state.device_info.clone(),
            timestamp: Utc::now(),
        })?;
    }

    // Log pass start
    logger.log(ForensicEvent::PassStart {
        pass_number,
        pass_name: pass_config.name.clone(),
        chunks_to_process: 0, // Will update below
        timestamp: Utc::now(),
    })?;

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
    if throttle.is_enabled() {
        info!(
            "Throttling enabled: sector_delay={}us, chunk_delay={}ms, max_speed={}MB/s, adaptive={}",
            options.timing.sector_delay_us,
            options.timing.chunk_delay_ms,
            options.timing.max_read_speed_mbps,
            options.timing.adaptive_throttle
        );
    }

    // Initialize power controller if enabled
    let mut power_controller = if let Some(ref power_config) = options.power_config {
        if power_config.enabled && !power_config.usb_hub.is_empty() {
            // Check if uhubctl is available
            match PowerController::check_uhubctl() {
                Ok(true) => {
                    let controller = PowerController::new(&power_config.usb_hub, power_config.usb_port)
                        .with_device_path(&device_path)
                        .with_power_off_duration(Duration::from_millis(power_config.power_off_ms))
                        .with_settle_duration(Duration::from_millis(power_config.power_on_wait_ms))
                        .with_device_timeout(Duration::from_millis(power_config.device_timeout_ms))
                        .with_min_cycle_interval(Duration::from_millis(power_config.min_cycle_interval_ms));
                    info!(
                        "Power cycling enabled: hub={}, port={}",
                        power_config.usb_hub, power_config.usb_port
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
        } else {
            debug!("Power cycling not configured");
            None
        }
    } else {
        None
    };

    // Determine which chunks to process based on pass config
    let chunks_to_process = determine_chunks_for_pass(&state, &options, &pass_config)?;

    if chunks_to_process.is_empty() {
        info!("No chunks to process for pass {}", pass_number);

        // Log pass end
        logger.log(ForensicEvent::PassEnd {
            pass_number,
            chunks_processed: 0,
            timestamp: Utc::now(),
        })?;

        // Log session end
        logger.log(ForensicEvent::SessionEnd {
            session_id: state.session_id,
            stats: RecoveryStats::default(),
            outcome: SessionOutcome::Complete,
            timestamp: Utc::now(),
        })?;
        logger.flush()?;

        return Ok(RunResult {
            pass_number,
            pass_name: pass_config.name,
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
        });
    }

    info!("Processing {} chunks in pass {}", chunks_to_process.len(), pass_number);

    // Initialize variant store if consistency checking or save_variants is enabled
    let mut variant_store = if pass_config.consistency_check || options.recovery_config.save_variants {
        match VariantStore::open(&options.output_dir) {
            Ok(store) => Some(store),
            Err(e) => {
                warn!("Failed to open variant store: {}", e);
                None
            }
        }
    } else {
        None
    };

    // Set up progress bar
    let progress = ProgressBar::new(chunks_to_process.len() as u64);
    progress.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} chunks ({eta}) Pass {msg}")
            .unwrap()
            .progress_chars("#>-"),
    );
    progress.set_message(format!("{}", pass_number));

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

    let chunks_dir = options.output_dir.join("chunks");
    let meta_dir = options.output_dir.join("meta");

    for chunk_id in chunks_to_process {
        progress.set_message(format!("{} - Chunk {}", pass_number, chunk_id));

        // Calculate sector range (absolute device sectors)
        let chunk_offset = chunk_id as u64 * state.sectors_per_chunk;
        let chunk_end_offset = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
            .min(state.total_sectors.saturating_sub(1));
        let start_sector = state.start_sector + chunk_offset;
        let end_sector = state.start_sector + chunk_end_offset;

        // Load existing metadata to track improvement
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

        // Reset throttle timing for this chunk
        throttle.before_chunk();

        match process_chunk_with_merge(
            chunk_id,
            &state,
            &mut reader,
            &chunks_dir,
            &meta_dir,
            options.dry_run,
            &mut logger,
            pass_number,
            options.merge_strategy,
            &existing_meta,
            options.fill_byte,
            &options.timing,
            &options.recovery_config,
            pass_config.consistency_check,
            &mut variant_store,
            &mut power_controller,
            pass_config.power_cycle_on_error,
            &mut throttle,
        ) {
            Ok(chunk_result) => {
                result.chunks_processed += 1;
                result.sectors_read += chunk_result.sectors_read;
                result.sectors_failed += chunk_result.sectors_failed;
                result.bytes_written += chunk_result.bytes_written;
                result.chunk_results.insert(chunk_id, chunk_result.status);

                // Track improvements
                if is_status_improved(previous_status, chunk_result.status) {
                    result.chunks_improved += 1;
                    info!(
                        "Chunk {} improved: {:?} -> {:?}",
                        chunk_id, previous_status, chunk_result.status
                    );
                }

                // Log chunk complete
                logger.log(ForensicEvent::ChunkComplete {
                    chunk_id,
                    status: chunk_result.status.clone(),
                    checksum: chunk_result.checksum.clone(),
                    duration_ms: chunk_start_time.elapsed().as_millis() as u64,
                    timestamp: Utc::now(),
                })?;

                match chunk_result.status {
                    ChunkStatus::Complete => result.chunks_complete += 1,
                    ChunkStatus::Partial => result.chunks_partial += 1,
                    ChunkStatus::Failed => result.chunks_failed += 1,
                    _ => {}
                }

                // Apply chunk throttle delay
                throttle.after_chunk(chunk_result.bytes_written);
            }
            Err(e) => {
                error!("Failed to process chunk {}: {}", chunk_id, e);
                result.chunk_results.insert(chunk_id, ChunkStatus::Failed);

                // Log chunk complete with failed status
                logger.log(ForensicEvent::ChunkComplete {
                    chunk_id,
                    status: ChunkStatus::Failed,
                    checksum: None,
                    duration_ms: chunk_start_time.elapsed().as_millis() as u64,
                    timestamp: Utc::now(),
                })?;

                result.chunks_failed += 1;
                result.chunks_processed += 1;

                // Apply chunk throttle delay even on error
                throttle.after_chunk(0);
            }
        }

        progress.inc(1);
    }

    progress.finish_with_message("Complete");

    result.duration = start_time.elapsed();

    // Save variant store index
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
        pass_number,
        chunks_processed: result.chunks_processed,
        timestamp: Utc::now(),
    })?;

    // Record pass in history
    let pass_run = PassRun {
        pass_number,
        pass_name: pass_config.name.clone(),
        config: pass_config,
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
    pass_history.save(&history_path)?;

    info!(
        "Pass {} complete: {} processed, {} complete, {} improved",
        pass_number, result.chunks_processed, result.chunks_complete, result.chunks_improved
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

    Ok(result)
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

/// Result of processing a single chunk
struct ChunkProcessResult {
    status: ChunkStatus,
    sectors_read: u64,
    sectors_failed: u64,
    bytes_written: u64,
    checksum: Option<String>,
}

/// Result of reading a sector with consistency checking
#[derive(Debug)]
struct ConsistencyReadResult {
    /// The chosen data for this sector
    data: Vec<u8>,
    /// Whether the sector was successfully read
    success: bool,
    /// Confidence level (0.0 - 1.0)
    confidence: f32,
    /// Number of unique variants seen
    variants_count: u8,
    /// All variants if they differed
    variants: Option<Vec<Vec<u8>>>,
}

/// Read a single sector with timeout
fn read_sector_with_timeout(
    reader: &mut SectorReader,
    sector: u64,
    timeout: Duration,
) -> Result<Vec<u8>> {
    match reader.read_sectors_with_timeout(sector, 1, timeout) {
        SectorReadResult::Ok(data) => Ok(data),
        SectorReadResult::Timeout => bail!("Read timeout for sector {}", sector),
        SectorReadResult::IoError(e) => bail!("I/O error reading sector {}: {}", sector, e),
        SectorReadResult::DeviceLost => bail!("Device lost while reading sector {}", sector),
    }
}

/// Perform a power cycle if controller is available and cycling is enabled
/// Returns true if power cycle was performed and device returned
fn try_power_cycle(
    power_controller: &mut Option<PowerController>,
    reason: PowerCycleReason,
    reader: &mut SectorReader,
    logger: &mut ForensicLogger,
) -> bool {
    let controller = match power_controller.as_mut() {
        Some(c) => c,
        None => return false,
    };

    if !controller.can_cycle() {
        debug!(
            "Power cycle skipped - too soon (wait {:?})",
            controller.time_until_can_cycle()
        );
        return false;
    }

    info!("Initiating power cycle due to {:?}", reason);

    // Log power cycle start event
    if let Err(e) = logger.log(ForensicEvent::PowerCycleStart {
        reason: format!("{:?}", reason),
        timestamp: Utc::now(),
    }) {
        warn!("Failed to log power cycle: {}", e);
    }

    // Close the reader before power cycling
    reader.close();

    // Perform power cycle
    match controller.cycle_sync(reason) {
        Ok(result) => {
            // Log power cycle completion
            if let Err(e) = logger.log(ForensicEvent::PowerCycleComplete {
                duration_ms: result.duration.as_millis() as u64,
                device_returned: result.device_returned,
                timestamp: Utc::now(),
            }) {
                warn!("Failed to log power cycle completion: {}", e);
            }

            if result.device_returned {
                info!(
                    "Power cycle successful - device returned after {:?}",
                    result.device_appear_time.unwrap_or_default()
                );

                // Re-open the reader
                if let Err(e) = reader.open() {
                    warn!("Failed to re-open device after power cycle: {}", e);
                    return false;
                }

                true
            } else {
                warn!("Power cycle completed but device did not return");
                false
            }
        }
        Err(e) => {
            warn!("Power cycle failed: {}", e);
            // Try to re-open the reader anyway
            if let Err(e) = reader.open() {
                warn!("Failed to re-open device: {}", e);
            }
            false
        }
    }
}

/// Read a single sector with retry after power cycle
fn read_sector_with_retry(
    reader: &mut SectorReader,
    sector: u64,
    timeout: Duration,
    power_controller: &mut Option<PowerController>,
    power_cycle_on_error: bool,
    logger: &mut ForensicLogger,
    max_retries: u8,
) -> SectorReadResult {
    let mut attempts = 0u8;

    loop {
        attempts += 1;
        let result = reader.read_sectors_with_timeout(sector, 1, timeout);

        match &result {
            SectorReadResult::Ok(_) => {
                if let Some(ref mut controller) = power_controller {
                    controller.report_read_result(true);
                }
                return result;
            }
            SectorReadResult::Timeout | SectorReadResult::IoError(_) | SectorReadResult::DeviceLost => {
                if let Some(ref mut controller) = power_controller {
                    controller.report_read_result(false);
                }

                // Check if we should retry with power cycle
                if power_cycle_on_error && attempts <= max_retries {
                    let reason = match &result {
                        SectorReadResult::Timeout => PowerCycleReason::ReadTimeout,
                        SectorReadResult::DeviceLost => PowerCycleReason::DeviceLost,
                        _ => PowerCycleReason::ReadError,
                    };

                    if try_power_cycle(power_controller, reason, reader, logger) {
                        debug!("Retrying sector {} after power cycle (attempt {})", sector, attempts + 1);
                        continue;
                    }
                }

                return result;
            }
        }
    }
}

/// Read a sector with consistency checking
///
/// Reads the sector multiple times and compares results.
/// If all reads match, returns high confidence.
/// If reads differ, stores variants and returns lower confidence.
fn read_sector_with_consistency(
    reader: &mut SectorReader,
    sector: u64,
    timeout: Duration,
    consistency_reads: u8,
    variant_store: &mut Option<&mut VariantStore>,
    pass_number: u8,
) -> ConsistencyReadResult {
    let mut reads: Vec<Vec<u8>> = Vec::new();
    let mut read_times: Vec<u64> = Vec::new();

    // Perform multiple reads
    for attempt in 0..consistency_reads {
        let read_start = Instant::now();
        match reader.read_sectors_with_timeout(sector, 1, timeout) {
            SectorReadResult::Ok(data) => {
                read_times.push(read_start.elapsed().as_millis() as u64);
                reads.push(data);
            }
            SectorReadResult::Timeout => {
                debug!("Consistency read {} for sector {} timed out", attempt + 1, sector);
                read_times.push(timeout.as_millis() as u64);
            }
            SectorReadResult::IoError(e) => {
                debug!("Consistency read {} for sector {} failed: {}", attempt + 1, sector, e);
            }
            SectorReadResult::DeviceLost => {
                warn!("Device lost during consistency read for sector {}", sector);
                break;
            }
        }
    }

    if reads.is_empty() {
        // All reads failed
        return ConsistencyReadResult {
            data: Vec::new(),
            success: false,
            confidence: 0.0,
            variants_count: 0,
            variants: None,
        };
    }

    // Count unique variants
    let mut unique_variants: Vec<Vec<u8>> = Vec::new();
    let mut variant_counts: Vec<u32> = Vec::new();

    for read_data in &reads {
        if let Some(idx) = unique_variants.iter().position(|v| v == read_data) {
            variant_counts[idx] += 1;
        } else {
            unique_variants.push(read_data.clone());
            variant_counts.push(1);
        }
    }

    // Calculate confidence based on most common variant
    let total_reads = reads.len() as f32;
    let max_count = *variant_counts.iter().max().unwrap_or(&0);
    let confidence = max_count as f32 / total_reads;

    // Choose the most common variant
    let best_variant_idx = variant_counts.iter()
        .enumerate()
        .max_by_key(|(_, &count)| count)
        .map(|(idx, _)| idx)
        .unwrap_or(0);
    let chosen_data = unique_variants[best_variant_idx].clone();

    // Store variants if there are multiple unique readings
    if unique_variants.len() > 1 {
        debug!(
            "Sector {} has {} variants (confidence: {:.1}%)",
            sector, unique_variants.len(), confidence * 100.0
        );

        // Store each variant
        if let Some(store) = variant_store {
            for (idx, variant_data) in unique_variants.iter().enumerate() {
                let read_duration_ms = read_times.get(idx).copied().unwrap_or(0);
                if let Err(e) = store.store_variant(
                    sector,
                    variant_data,
                    pass_number,
                    read_duration_ms,
                    0, // retries
                ) {
                    warn!("Failed to store variant for sector {}: {}", sector, e);
                }
            }
        }
    }

    ConsistencyReadResult {
        data: chosen_data,
        success: true,
        confidence,
        variants_count: unique_variants.len() as u8,
        variants: if unique_variants.len() > 1 {
            Some(unique_variants)
        } else {
            None
        },
    }
}

/// Process a single chunk with merge support (additive-only updates)
fn process_chunk_with_merge(
    chunk_id: u32,
    state: &RecoveryState,
    reader: &mut SectorReader,
    chunks_dir: &Path,
    meta_dir: &Path,
    dry_run: bool,
    logger: &mut ForensicLogger,
    pass_number: u8,
    merge_strategy: MergeStrategy,
    existing_meta: &ChunkMeta,
    fill_byte: u8,
    timing: &TimingConfig,
    recovery_config: &RecoveryConfig,
    consistency_check: bool,
    variant_store: &mut Option<VariantStore>,
    power_controller: &mut Option<PowerController>,
    power_cycle_on_error: bool,
    throttle: &mut ThrottleController,
) -> Result<ChunkProcessResult> {
    // Calculate sector range for this chunk (absolute device sectors)
    let chunk_offset = chunk_id as u64 * state.sectors_per_chunk;
    let chunk_end_offset = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
        .min(state.total_sectors.saturating_sub(1));
    let start_sector = state.start_sector + chunk_offset;
    let end_sector = state.start_sector + chunk_end_offset;
    let sector_count = end_sector - start_sector + 1;
    let expected_bytes = sector_count * state.sector_size as u64;

    debug!(
        "Processing chunk {}: sectors {}-{} ({} sectors, {} bytes expected)",
        chunk_id, start_sector, end_sector, sector_count, expected_bytes
    );

    // Log read attempt
    logger.log(ForensicEvent::ReadAttempt {
        sector_start: start_sector,
        sector_count,
        attempt: 1,
        timestamp: Utc::now(),
    })?;

    // Get timeout from config
    let read_timeout = Duration::from_millis(timing.read_timeout_ms);

    // Track uncertain sectors for consistency checking
    let mut uncertain_sectors: Vec<UncertainSector> = Vec::new();

    // Try bulk read first (fast path) - with timeout
    let read_start = Instant::now();
    let read_result = reader.read_sectors_with_timeout(start_sector, sector_count, read_timeout);
    let read_duration_ms = read_start.elapsed().as_millis() as u64;

    // Track which sectors actually failed (for metadata)
    let mut failed_sector_list: Vec<u64> = Vec::new();

    let (data, sectors_read, sectors_failed) = match read_result {
        SectorReadResult::Ok(data) if data.len() as u64 == expected_bytes => {
            // Fast path: got all data
            if consistency_check {
                // Need to verify each sector with consistency checking
                let mut output = vec![fill_byte; expected_bytes as usize];
                let mut ok_count = 0u64;
                let mut fail_count = 0u64;

                info!("Chunk {}: running consistency check ({} reads per sector)",
                    chunk_id, recovery_config.consistency_reads);

                for sector_idx in 0..sector_count {
                    let sector = start_sector + sector_idx;
                    let offset = sector_idx as usize * state.sector_size as usize;

                    let consistency_result = read_sector_with_consistency(
                        reader,
                        sector,
                        read_timeout,
                        recovery_config.consistency_reads,
                        &mut variant_store.as_mut(),
                        pass_number,
                    );

                    if consistency_result.success {
                        output[offset..offset + state.sector_size as usize]
                            .copy_from_slice(&consistency_result.data);
                        ok_count += 1;
                        throttle.report_success();

                        // Track uncertain sectors (low confidence)
                        if consistency_result.confidence < recovery_config.consistency_threshold {
                            uncertain_sectors.push(UncertainSector {
                                sector,
                                confidence: consistency_result.confidence,
                                variants_saved: consistency_result.variants_count,
                                chosen_variant: Some(0), // Always choose first/most common
                            });
                        }
                    } else {
                        failed_sector_list.push(sector);
                        fail_count += 1;
                        throttle.report_error();
                    }
                    throttle.after_sector_read();
                }

                logger.log(ForensicEvent::ReadSuccess {
                    sector_start: start_sector,
                    sector_count,
                    duration_ms: read_start.elapsed().as_millis() as u64,
                    bytes_read: ok_count * state.sector_size as u64,
                    timestamp: Utc::now(),
                })?;

                if !uncertain_sectors.is_empty() {
                    info!(
                        "Chunk {}: {} sectors with low confidence (< {:.0}%)",
                        chunk_id, uncertain_sectors.len(), recovery_config.consistency_threshold * 100.0
                    );
                }

                (output, ok_count, fail_count)
            } else {
                // No consistency check - use bulk data directly
                logger.log(ForensicEvent::ReadSuccess {
                    sector_start: start_sector,
                    sector_count,
                    duration_ms: read_duration_ms,
                    bytes_read: data.len() as u64,
                    timestamp: Utc::now(),
                })?;
                (data, sector_count, 0u64)
            }
        }
        SectorReadResult::Ok(partial_data) => {
            // Partial read - we need to read sector by sector to find exact failures
            warn!(
                "Chunk {}: bulk read got {} bytes, expected {}",
                chunk_id, partial_data.len(), expected_bytes
            );

            // Build output buffer with fill bytes
            let mut output = vec![fill_byte; expected_bytes as usize];
            let mut fail_count = 0u64;

            // Copy what we got from the bulk read (it's the beginning sectors)
            let bulk_sectors = partial_data.len() / state.sector_size as usize;
            output[..partial_data.len()].copy_from_slice(&partial_data);
            let mut ok_count = bulk_sectors as u64;

            // Try to read remaining sectors one by one (with timeout and optional power cycling)
            for sector_idx in bulk_sectors as u64..sector_count {
                let sector = start_sector + sector_idx;
                let offset = sector_idx as usize * state.sector_size as usize;

                if consistency_check {
                    let consistency_result = read_sector_with_consistency(
                        reader,
                        sector,
                        read_timeout,
                        recovery_config.consistency_reads,
                        &mut variant_store.as_mut(),
                        pass_number,
                    );

                    if consistency_result.success {
                        output[offset..offset + state.sector_size as usize]
                            .copy_from_slice(&consistency_result.data);
                        ok_count += 1;
                        throttle.report_success();

                        if consistency_result.confidence < recovery_config.consistency_threshold {
                            uncertain_sectors.push(UncertainSector {
                                sector,
                                confidence: consistency_result.confidence,
                                variants_saved: consistency_result.variants_count,
                                chosen_variant: Some(0), // Always choose first/most common
                            });
                        }
                    } else {
                        failed_sector_list.push(sector);
                        fail_count += 1;
                        throttle.report_error();
                    }
                    throttle.after_sector_read();
                } else {
                    // Use retry with power cycling for individual sectors
                    let max_retries = if power_cycle_on_error { recovery_config.max_chunk_retries } else { 0 };
                    match read_sector_with_retry(
                        reader, sector, read_timeout,
                        power_controller, power_cycle_on_error, logger, max_retries
                    ) {
                        SectorReadResult::Ok(sector_data) if sector_data.len() == state.sector_size as usize => {
                            output[offset..offset + state.sector_size as usize]
                                .copy_from_slice(&sector_data);
                            ok_count += 1;
                            throttle.report_success();
                        }
                        _ => {
                            failed_sector_list.push(sector);
                            fail_count += 1;
                            throttle.report_error();
                            debug!("Sector {} failed, filled with 0x{:02X}", sector, fill_byte);
                        }
                    }
                    throttle.after_sector_read();
                }
            }

            logger.log(ForensicEvent::ReadSuccess {
                sector_start: start_sector,
                sector_count,
                duration_ms: read_start.elapsed().as_millis() as u64,
                bytes_read: ok_count * state.sector_size as u64,
                timestamp: Utc::now(),
            })?;

            if fail_count > 0 {
                warn!(
                    "Chunk {}: {} sectors OK, {} sectors failed (filled with 0x{:02X})",
                    chunk_id, ok_count, fail_count, fill_byte
                );
            }

            (output, ok_count, fail_count)
        }
        SectorReadResult::Timeout => {
            // Bulk read timed out - try power cycle first, then sector by sector
            warn!(
                "Chunk {}: bulk read timed out after {:?}",
                chunk_id, read_timeout
            );

            // Try power cycle if enabled
            if power_cycle_on_error {
                if try_power_cycle(power_controller, PowerCycleReason::ReadTimeout, reader, logger) {
                    info!("Power cycle completed, continuing with sector-by-sector read");
                }
            }

            let mut output = vec![fill_byte; expected_bytes as usize];
            let mut ok_count = 0u64;
            let mut fail_count = 0u64;

            for sector_idx in 0..sector_count {
                let sector = start_sector + sector_idx;
                let offset = sector_idx as usize * state.sector_size as usize;

                if consistency_check {
                    let consistency_result = read_sector_with_consistency(
                        reader,
                        sector,
                        read_timeout,
                        recovery_config.consistency_reads,
                        &mut variant_store.as_mut(),
                        pass_number,
                    );

                    if consistency_result.success {
                        output[offset..offset + state.sector_size as usize]
                            .copy_from_slice(&consistency_result.data);
                        ok_count += 1;
                        throttle.report_success();

                        if consistency_result.confidence < recovery_config.consistency_threshold {
                            uncertain_sectors.push(UncertainSector {
                                sector,
                                confidence: consistency_result.confidence,
                                variants_saved: consistency_result.variants_count,
                                chosen_variant: Some(0), // Always choose first/most common
                            });
                        }
                    } else {
                        failed_sector_list.push(sector);
                        fail_count += 1;
                        throttle.report_error();
                    }
                    throttle.after_sector_read();
                } else {
                    // Use retry with power cycling for individual sectors
                    let max_retries = if power_cycle_on_error { recovery_config.max_chunk_retries } else { 0 };
                    match read_sector_with_retry(
                        reader, sector, read_timeout,
                        power_controller, power_cycle_on_error, logger, max_retries
                    ) {
                        SectorReadResult::Ok(sector_data) if sector_data.len() == state.sector_size as usize => {
                            output[offset..offset + state.sector_size as usize]
                                .copy_from_slice(&sector_data);
                            ok_count += 1;
                            throttle.report_success();
                        }
                        _ => {
                            failed_sector_list.push(sector);
                            fail_count += 1;
                            throttle.report_error();
                            debug!("Sector {} failed/timeout, filled with 0x{:02X}", sector, fill_byte);
                        }
                    }
                    throttle.after_sector_read();
                }
            }

            if ok_count > 0 {
                logger.log(ForensicEvent::ReadSuccess {
                    sector_start: start_sector,
                    sector_count: ok_count,
                    duration_ms: read_start.elapsed().as_millis() as u64,
                    bytes_read: ok_count * state.sector_size as u64,
                    timestamp: Utc::now(),
                })?;
            }

            if fail_count > 0 {
                logger.log(ForensicEvent::ReadFailure {
                    sector_start: start_sector,
                    sector_count: fail_count,
                    error: format!("{} sectors timed out or unreadable", fail_count),
                    duration_ms: read_start.elapsed().as_millis() as u64,
                    timestamp: Utc::now(),
                })?;
            }

            warn!(
                "Chunk {}: {} sectors OK, {} sectors failed (filled with 0x{:02X})",
                chunk_id, ok_count, fail_count, fill_byte
            );

            (output, ok_count, fail_count)
        }
        SectorReadResult::IoError(ref e) => {
            // I/O error - try power cycle first, then sector by sector
            warn!(
                "Chunk {}: bulk read failed (I/O error: {})",
                chunk_id, e
            );

            // Try power cycle if enabled
            if power_cycle_on_error {
                if try_power_cycle(power_controller, PowerCycleReason::ReadError, reader, logger) {
                    info!("Power cycle completed, continuing with sector-by-sector read");
                }
            }

            let mut output = vec![fill_byte; expected_bytes as usize];
            let mut ok_count = 0u64;
            let mut fail_count = 0u64;

            for sector_idx in 0..sector_count {
                let sector = start_sector + sector_idx;
                let offset = sector_idx as usize * state.sector_size as usize;

                if consistency_check {
                    let consistency_result = read_sector_with_consistency(
                        reader,
                        sector,
                        read_timeout,
                        recovery_config.consistency_reads,
                        &mut variant_store.as_mut(),
                        pass_number,
                    );

                    if consistency_result.success {
                        output[offset..offset + state.sector_size as usize]
                            .copy_from_slice(&consistency_result.data);
                        ok_count += 1;
                        throttle.report_success();

                        if consistency_result.confidence < recovery_config.consistency_threshold {
                            uncertain_sectors.push(UncertainSector {
                                sector,
                                confidence: consistency_result.confidence,
                                variants_saved: consistency_result.variants_count,
                                chosen_variant: Some(0),
                            });
                        }
                    } else {
                        failed_sector_list.push(sector);
                        fail_count += 1;
                        throttle.report_error();
                    }
                    throttle.after_sector_read();
                } else {
                    // Use retry with power cycling for individual sectors
                    let max_retries = if power_cycle_on_error { recovery_config.max_chunk_retries } else { 0 };
                    match read_sector_with_retry(
                        reader, sector, read_timeout,
                        power_controller, power_cycle_on_error, logger, max_retries
                    ) {
                        SectorReadResult::Ok(sector_data) if sector_data.len() == state.sector_size as usize => {
                            output[offset..offset + state.sector_size as usize]
                                .copy_from_slice(&sector_data);
                            ok_count += 1;
                            throttle.report_success();
                        }
                        _ => {
                            failed_sector_list.push(sector);
                            fail_count += 1;
                            throttle.report_error();
                            debug!("Sector {} failed, filled with 0x{:02X}", sector, fill_byte);
                        }
                    }
                    throttle.after_sector_read();
                }
            }

            if ok_count > 0 {
                logger.log(ForensicEvent::ReadSuccess {
                    sector_start: start_sector,
                    sector_count: ok_count,
                    duration_ms: read_start.elapsed().as_millis() as u64,
                    bytes_read: ok_count * state.sector_size as u64,
                    timestamp: Utc::now(),
                })?;
            }

            if fail_count > 0 {
                logger.log(ForensicEvent::ReadFailure {
                    sector_start: start_sector,
                    sector_count: fail_count,
                    error: format!("{} sectors unreadable", fail_count),
                    duration_ms: read_start.elapsed().as_millis() as u64,
                    timestamp: Utc::now(),
                })?;
            }

            warn!(
                "Chunk {}: {} sectors OK, {} sectors failed (filled with 0x{:02X})",
                chunk_id, ok_count, fail_count, fill_byte
            );

            (output, ok_count, fail_count)
        }
        SectorReadResult::DeviceLost => {
            // Device lost - power cycle is essential here
            warn!(
                "Chunk {}: bulk read failed (device lost)",
                chunk_id
            );

            // Log device lost event
            if let Err(e) = logger.log(ForensicEvent::DeviceLost {
                path: state.device_info.as_ref().map(|d| d.path.to_string_lossy().to_string()).unwrap_or_default(),
                during_operation: true,
                timestamp: Utc::now(),
            }) {
                warn!("Failed to log device lost: {}", e);
            }

            // Power cycle is critical when device is lost
            if power_cycle_on_error {
                if try_power_cycle(power_controller, PowerCycleReason::DeviceLost, reader, logger) {
                    info!("Power cycle completed, device restored - continuing with sector-by-sector read");
                } else {
                    warn!("Power cycle failed or device did not return - will attempt reads anyway");
                }
            }

            let mut output = vec![fill_byte; expected_bytes as usize];
            let mut ok_count = 0u64;
            let mut fail_count = 0u64;

            for sector_idx in 0..sector_count {
                let sector = start_sector + sector_idx;
                let offset = sector_idx as usize * state.sector_size as usize;

                if consistency_check {
                    let consistency_result = read_sector_with_consistency(
                        reader,
                        sector,
                        read_timeout,
                        recovery_config.consistency_reads,
                        &mut variant_store.as_mut(),
                        pass_number,
                    );

                    if consistency_result.success {
                        output[offset..offset + state.sector_size as usize]
                            .copy_from_slice(&consistency_result.data);
                        ok_count += 1;
                        throttle.report_success();

                        if consistency_result.confidence < recovery_config.consistency_threshold {
                            uncertain_sectors.push(UncertainSector {
                                sector,
                                confidence: consistency_result.confidence,
                                variants_saved: consistency_result.variants_count,
                                chosen_variant: Some(0), // Always choose first/most common
                            });
                        }
                    } else {
                        failed_sector_list.push(sector);
                        fail_count += 1;
                        throttle.report_error();
                    }
                    throttle.after_sector_read();
                } else {
                    // Use retry with power cycling for individual sectors
                    let max_retries = if power_cycle_on_error { recovery_config.max_chunk_retries } else { 0 };
                    match read_sector_with_retry(
                        reader, sector, read_timeout,
                        power_controller, power_cycle_on_error, logger, max_retries
                    ) {
                        SectorReadResult::Ok(sector_data) if sector_data.len() == state.sector_size as usize => {
                            output[offset..offset + state.sector_size as usize]
                                .copy_from_slice(&sector_data);
                            ok_count += 1;
                            throttle.report_success();
                        }
                        _ => {
                            failed_sector_list.push(sector);
                            fail_count += 1;
                            throttle.report_error();
                            debug!("Sector {} failed, filled with 0x{:02X}", sector, fill_byte);
                        }
                    }
                    throttle.after_sector_read();
                }
            }

            if ok_count > 0 {
                logger.log(ForensicEvent::ReadSuccess {
                    sector_start: start_sector,
                    sector_count: ok_count,
                    duration_ms: read_start.elapsed().as_millis() as u64,
                    bytes_read: ok_count * state.sector_size as u64,
                    timestamp: Utc::now(),
                })?;
            }

            if fail_count > 0 {
                logger.log(ForensicEvent::ReadFailure {
                    sector_start: start_sector,
                    sector_count: fail_count,
                    error: format!("{} sectors unreadable", fail_count),
                    duration_ms: read_start.elapsed().as_millis() as u64,
                    timestamp: Utc::now(),
                })?;
            }

            warn!(
                "Chunk {}: {} sectors OK, {} sectors failed (filled with 0x{:02X})",
                chunk_id, ok_count, fail_count, fill_byte
            );

            (output, ok_count, fail_count)
        }
    };

    let is_complete = sectors_failed == 0;
    let actual_bytes = data.len() as u64; // Should always be expected_bytes now

    let bytes_written;
    let status;

    if dry_run {
        bytes_written = 0;
        status = if is_complete { ChunkStatus::Complete } else { ChunkStatus::Partial };
        debug!("Dry run: would write {} bytes for chunk {}", data.len(), chunk_id);
    } else {
        // Get chunks_per_directory from config
        let chunks_per_directory = state
            .config_snapshot
            .as_ref()
            .map(|c| c.output.chunks_per_directory)
            .unwrap_or(0);

        // Calculate chunk path (with subdirectory if configured)
        let chunk_relative = chunk_relative_path(chunk_id, start_sector, end_sector, chunks_per_directory);
        let chunk_path = chunks_dir.join(&chunk_relative);

        // Create subdirectory if needed
        if chunks_per_directory > 0 {
            if let Some(parent) = chunk_path.parent() {
                fs::create_dir_all(parent)
                    .with_context(|| format!("Failed to create chunk subdirectory: {:?}", parent))?;
            }
        }

        // Only write if we have complete data, or if no file exists yet
        let should_write = if chunk_path.exists() {
            // Check existing file size
            let existing_size = fs::metadata(&chunk_path)
                .map(|m| m.len())
                .unwrap_or(0);
            // Only overwrite if new data is larger or complete
            actual_bytes > existing_size || is_complete
        } else {
            true
        };

            // Use merge strategy to combine with existing data
        let merge_result = merge_chunk_data(
            chunk_id,
            &chunk_path,
            &data,
            sectors_read,
            state.sector_size,
            merge_strategy,
        )?;

        let final_data = merge_result.data;
        // Use our tracked sectors_read, not merge_result which doesn't know about fills
        let final_sectors_ok = sectors_read.max(merge_result.sectors_ok);
        let final_bytes = final_data.len() as u64;
        // Complete means no failed sectors, not just having the right file size
        let final_is_complete = sectors_failed == 0 && failed_sector_list.is_empty();

        if should_write || matches!(merge_result.source, crate::recovery::MergeSource::Merged) {
            let mut file = File::create(&chunk_path)
                .with_context(|| format!("Failed to create chunk file: {:?}", chunk_path))?;

            file.write_all(&final_data)
                .with_context(|| format!("Failed to write chunk file: {:?}", chunk_path))?;

            file.sync_all()
                .with_context(|| "Failed to sync chunk file")?;

            // Verify written size
            let written_size = fs::metadata(&chunk_path)
                .map(|m| m.len())
                .unwrap_or(0);

            if written_size != final_bytes {
                warn!(
                    "Chunk {}: write verification failed - wrote {} but file is {} bytes",
                    chunk_id, final_bytes, written_size
                );
            }

            bytes_written = written_size;

            debug!(
                "Chunk {}: merged data ({:?}), {} bytes",
                chunk_id, merge_result.source, bytes_written
            );
        } else {
            // Keep existing file
            bytes_written = fs::metadata(&chunk_path)
                .map(|m| m.len())
                .unwrap_or(0);
            debug!("Chunk {}: keeping existing file ({} bytes)", chunk_id, bytes_written);
        }

        // Create new metadata for this read attempt
        let mut new_meta = ChunkMeta::new(chunk_id, start_sector, end_sector);

        // Status is based on whether any sectors failed, not file size
        // (file size is always expected_bytes now because we pad)
        new_meta.status = if sectors_failed == 0 {
            ChunkStatus::Complete
        } else if sectors_read > 0 {
            ChunkStatus::Partial
        } else {
            ChunkStatus::Failed
        };
        new_meta.sectors_ok = sectors_read; // Actual sectors read, not filled
        new_meta.read_times_ms.push(read_start.elapsed().as_millis() as u64);
        new_meta.completed_in_pass = if new_meta.status == ChunkStatus::Complete {
            Some(pass_number)
        } else {
            None
        };

        // Use the actual list of failed sectors (exact positions, not assumed at end)
        new_meta.sectors_failed = failed_sector_list.clone();

        // Add uncertain sectors from consistency checking
        new_meta.sectors_uncertain = uncertain_sectors;

        // Merge with existing metadata (additive - keeps best information)
        let merged_meta = merge_chunk_meta(existing_meta, &new_meta);

        // Compute checksum for complete chunks
        if merged_meta.status == ChunkStatus::Complete {
            let mut hasher = Sha256::new();
            hasher.update(&final_data);
            let hash: [u8; 32] = hasher.finalize().into();
            let mut final_meta = merged_meta.clone();
            final_meta.checksum = Some(hash);
            final_meta.completed_at = Some(chrono::Utc::now());
            save_chunk_meta(&final_meta, meta_dir)?;
            status = final_meta.status;
        } else {
            save_chunk_meta(&merged_meta, meta_dir)?;
            status = merged_meta.status;
        }

        debug!(
            "Chunk {} processed: {} bytes written, status={:?}",
            chunk_id, bytes_written, status
        );
    }

    // Compute checksum for successfully read data
    let checksum = if !data.is_empty() {
        let mut hasher = Sha256::new();
        hasher.update(&data);
        let hash = hasher.finalize();
        Some(hash.iter().map(|b| format!("{:02x}", b)).collect())
    } else {
        None
    };

    Ok(ChunkProcessResult {
        status,
        sectors_read,
        sectors_failed,
        bytes_written,
        checksum,
    })
}

/// Determine which chunks to process based on pass configuration
fn determine_chunks_for_pass(
    state: &RecoveryState,
    options: &RunOptions,
    pass_config: &PassConfig,
) -> Result<Vec<u32>> {
    // Create selector from pass config
    let mut selector = ChunkSelector::from_config(pass_config);

    // Override with explicit options if provided
    if options.chunk.is_some() || options.from_chunk.is_some() || options.to_chunk.is_some() {
        selector.from_chunk = options.from_chunk;
        selector.to_chunk = options.to_chunk;
    }
    if options.reverse {
        selector.reverse = true;
    }

    // Handle specific chunk option
    if let Some(chunk_id) = options.chunk {
        if chunk_id >= state.total_chunks {
            bail!("Chunk {} does not exist (max: {})", chunk_id, state.total_chunks - 1);
        }
        return Ok(vec![chunk_id]);
    }

    let meta_dir = options.output_dir.join("meta");
    let chunks_dir = options.output_dir.join("chunks");

    // Get chunks_per_directory from config
    let chunks_per_directory = state
        .config_snapshot
        .as_ref()
        .map(|c| c.output.chunks_per_directory)
        .unwrap_or(0);

    // Use selector to get chunks
    let mut chunks = selector.select_chunks(state.total_chunks, &meta_dir)?;

    // Additional filtering based on options
    if options.skip_complete {
        let original_count = chunks.len();

        chunks.retain(|&chunk_id| {
            let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
            if let Ok(content) = fs::read_to_string(&meta_path) {
                if let Ok(meta) = serde_json::from_str::<ChunkMeta>(&content) {
                    if meta.status == ChunkStatus::Complete {
                        // Verify actual file size
                        let expected_sectors = meta.end_sector - meta.start_sector + 1;
                        let expected_bytes = expected_sectors * state.sector_size as u64;

                        // Try to find chunk file (check both subdirectory and flat structure)
                        let chunk_path = find_chunk_path(
                            &chunks_dir,
                            chunk_id,
                            meta.start_sector,
                            meta.end_sector,
                            chunks_per_directory,
                        );

                        if let Some(path) = chunk_path {
                            if let Ok(file_meta) = fs::metadata(&path) {
                                if file_meta.len() == expected_bytes {
                                    return false;
                                }
                                warn!(
                                    "Chunk {} marked complete but file size mismatch ({} vs {} expected)",
                                    chunk_id, file_meta.len(), expected_bytes
                                );
                            }
                        }
                    }
                }
            }
            true
        });

        let skipped = original_count - chunks.len();
        if skipped > 0 {
            info!("Skipping {} already complete chunks", skipped);
        }
    }

    Ok(chunks)
}

/// Determine which chunks to process based on options (legacy)
fn determine_chunks(state: &RecoveryState, options: &RunOptions) -> Result<Vec<u32>> {
    let mut chunks: Vec<u32>;

    if let Some(chunk_id) = options.chunk {
        // Specific chunk
        if chunk_id >= state.total_chunks {
            bail!("Chunk {} does not exist (max: {})", chunk_id, state.total_chunks - 1);
        }
        chunks = vec![chunk_id];
    } else {
        // Range of chunks
        let from = options.from_chunk.unwrap_or(0);
        let to = options.to_chunk.unwrap_or(state.total_chunks - 1);

        if from >= state.total_chunks || to >= state.total_chunks {
            bail!(
                "Chunk range {}-{} is invalid (max: {})",
                from,
                to,
                state.total_chunks - 1
            );
        }

        chunks = (from..=to).collect();
    }

    // Filter out complete chunks if skip_complete is enabled
    if options.skip_complete {
        let meta_dir = options.output_dir.join("meta");
        let chunks_dir = options.output_dir.join("chunks");
        let original_count = chunks.len();

        // Get chunks_per_directory from config
        let chunks_per_directory = state
            .config_snapshot
            .as_ref()
            .map(|c| c.output.chunks_per_directory)
            .unwrap_or(0);

        chunks.retain(|&chunk_id| {
            let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
            if let Ok(content) = fs::read_to_string(&meta_path) {
                if let Ok(meta) = serde_json::from_str::<ChunkMeta>(&content) {
                    // Only skip if status is complete AND file size matches expected
                    if meta.status == ChunkStatus::Complete {
                        // Verify actual file size
                        let expected_sectors = meta.end_sector - meta.start_sector + 1;
                        let expected_bytes = expected_sectors * state.sector_size as u64;

                        // Try to find chunk file (check both subdirectory and flat structure)
                        let chunk_path = find_chunk_path(
                            &chunks_dir,
                            chunk_id,
                            meta.start_sector,
                            meta.end_sector,
                            chunks_per_directory,
                        );

                        if let Some(path) = chunk_path {
                            if let Ok(file_meta) = fs::metadata(&path) {
                                if file_meta.len() == expected_bytes {
                                    // File size matches, skip this chunk
                                    return false;
                                } else {
                                    // File size mismatch - need to retry
                                    warn!(
                                        "Chunk {} marked complete but file size mismatch ({} vs {} expected) - will retry",
                                        chunk_id, file_meta.len(), expected_bytes
                                    );
                                    return true;
                                }
                            }
                        }
                    }
                    // Not complete, keep for processing
                    return true;
                }
            }
            // Keep chunk if we can't read metadata (assume pending)
            true
        });

        let skipped = original_count - chunks.len();
        if skipped > 0 {
            info!("Skipping {} already complete chunks", skipped);
        }
    }

    // Reverse if requested
    if options.reverse {
        chunks.reverse();
    }

    Ok(chunks)
}

/// Find chunk file, checking both subdirectory structure and flat structure
///
/// Returns the first existing path, preferring subdirectory if chunks_per_directory > 0
fn find_chunk_path(
    chunks_dir: &Path,
    chunk_id: u32,
    start_sector: u64,
    end_sector: u64,
    chunks_per_directory: u32,
) -> Option<PathBuf> {
    // Calculate both possible paths
    let relative = chunk_relative_path(chunk_id, start_sector, end_sector, chunks_per_directory);
    let subdir_path = chunks_dir.join(&relative);

    // If using subdirectories, check that path first
    if chunks_per_directory > 0 && subdir_path.exists() {
        return Some(subdir_path);
    }

    // Fall back to flat structure (for backward compatibility)
    let flat_filename = format!(
        "{:06}_{:011}-{:011}.bin",
        chunk_id, start_sector, end_sector
    );
    let flat_path = chunks_dir.join(&flat_filename);
    if flat_path.exists() {
        return Some(flat_path);
    }

    // If chunks_per_directory > 0 but file doesn't exist yet, return the subdirectory path
    // (this is where new files should be written)
    if chunks_per_directory > 0 {
        return Some(subdir_path);
    }

    // Return flat path as default for new files when chunks_per_directory = 0
    Some(flat_path)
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
    fn test_determine_chunks_single() {
        let state = RecoveryState::new(1000, 512, 100, 0, 999);
        let options = RunOptions {
            output_dir: PathBuf::new(),
            pass: None,
            pass_config: None,
            chunk: Some(5),
            from_chunk: None,
            to_chunk: None,
            reverse: false,
            dry_run: false,
            read_mode: ReadMode::Buffered,
            skip_complete: false,
            merge_strategy: MergeStrategy::KeepBest,
            fill_byte: 0x00,
            timing: TimingConfig::default(),
            recovery_config: RecoveryConfig::default(),
            power_config: None,
        };

        let chunks = determine_chunks(&state, &options).unwrap();
        assert_eq!(chunks, vec![5]);
    }

    #[test]
    fn test_determine_chunks_range() {
        let state = RecoveryState::new(1000, 512, 100, 0, 999);
        let options = RunOptions {
            output_dir: PathBuf::new(),
            pass: None,
            pass_config: None,
            chunk: None,
            from_chunk: Some(2),
            to_chunk: Some(5),
            reverse: false,
            dry_run: false,
            read_mode: ReadMode::Buffered,
            skip_complete: false,
            merge_strategy: MergeStrategy::KeepBest,
            fill_byte: 0x00,
            timing: TimingConfig::default(),
            recovery_config: RecoveryConfig::default(),
            power_config: None,
        };

        let chunks = determine_chunks(&state, &options).unwrap();
        assert_eq!(chunks, vec![2, 3, 4, 5]);
    }

    #[test]
    fn test_determine_chunks_reverse() {
        let state = RecoveryState::new(1000, 512, 100, 0, 999);
        let options = RunOptions {
            output_dir: PathBuf::new(),
            pass: None,
            pass_config: None,
            chunk: None,
            from_chunk: Some(2),
            to_chunk: Some(5),
            reverse: true,
            dry_run: false,
            read_mode: ReadMode::Buffered,
            skip_complete: false,
            merge_strategy: MergeStrategy::KeepBest,
            fill_byte: 0x00,
            timing: TimingConfig::default(),
            recovery_config: RecoveryConfig::default(),
            power_config: None,
        };

        let chunks = determine_chunks(&state, &options).unwrap();
        assert_eq!(chunks, vec![5, 4, 3, 2]);
    }
}
