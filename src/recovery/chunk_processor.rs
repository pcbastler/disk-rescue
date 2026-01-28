//! Chunk processing logic
//!
//! Breaks up the large process_chunk_with_merge function into smaller,
//! focused functions. Each function does one thing well.

use anyhow::{Context, Result};
use chrono::Utc;
use sha2::{Sha256, Digest};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

use crate::chunk::{ChunkMeta, ChunkStatus, UncertainSector, chunk_relative_path};
use crate::config::{TimingConfig, RecoveryConfig};
use crate::device::{SectorReader, SectorReadResult};
use crate::logging::{ForensicEvent, ForensicLogger};
use crate::power::{PowerController, PowerCycleReason};
use crate::recovery::{
    MergeStrategy, VariantStore, ThrottleController,
    merge_chunk_data, merge_chunk_meta, save_chunk_meta,
};
use crate::recovery::sector_read::{
    read_sectors_bulk,
    read_sector_with_retry, read_sector_with_consistency,
    try_power_cycle,
};

/// Context for processing chunks - groups related mutable state
pub struct ProcessContext<'a> {
    pub reader: &'a mut SectorReader,
    pub logger: &'a mut ForensicLogger,
    pub throttle: &'a mut ThrottleController,
    pub power_controller: &'a mut Option<PowerController>,
    pub variant_store: &'a mut Option<VariantStore>,
    pub sector_size: u32,
    pub sectors_per_chunk: u64,
    pub start_sector: u64,
    pub total_sectors: u64,
    pub chunks_per_directory: u32,
}

/// Options for processing a chunk
pub struct ProcessOptions {
    pub pass_number: u8,
    pub merge_strategy: MergeStrategy,
    pub fill_byte: u8,
    pub timing: TimingConfig,
    pub recovery_config: RecoveryConfig,
    pub consistency_check: bool,
    pub power_cycle_on_error: bool,
    pub dry_run: bool,
}

/// Result of processing a single chunk
pub struct ChunkProcessResult {
    pub status: ChunkStatus,
    pub sectors_read: u64,
    pub sectors_failed: u64,
    pub bytes_written: u64,
    pub checksum: Option<String>,
}

/// Intermediate result of reading chunk sectors
struct ChunkReadResult {
    data: Vec<u8>,
    sectors_ok: u64,
    sectors_failed: u64,
    failed_sectors: Vec<u64>,
    uncertain_sectors: Vec<UncertainSector>,
}

/// Process a single chunk
///
/// Main entry point for chunk processing. Coordinates reading, merging, and writing.
pub fn process_chunk(
    chunk_id: u32,
    ctx: &mut ProcessContext,
    options: &ProcessOptions,
    existing_meta: &ChunkMeta,
    chunks_dir: &Path,
    meta_dir: &Path,
) -> Result<ChunkProcessResult> {
    let (start_sector, end_sector) = calculate_sector_range_for_chunk(
        chunk_id,
        ctx.sectors_per_chunk,
        ctx.total_sectors,
        ctx.start_sector,
    );
    let sector_count = end_sector - start_sector + 1;
    let expected_bytes = sector_count * ctx.sector_size as u64;

    debug!(
        "Processing chunk {}: sectors {}-{} ({} sectors, {} bytes expected)",
        chunk_id, start_sector, end_sector, sector_count, expected_bytes
    );

    // Log read attempt
    ctx.logger.log(ForensicEvent::ReadAttempt {
        sector_start: start_sector,
        sector_count,
        attempt: 1,
        timestamp: Utc::now(),
    })?;

    let read_timeout = Duration::from_millis(options.timing.read_timeout_ms);
    let read_start = Instant::now();

    // Read all sectors for this chunk
    let read_result = read_chunk_sectors(
        ctx,
        start_sector,
        sector_count,
        expected_bytes,
        read_timeout,
        options,
    )?;

    // Log read results
    log_read_results(ctx, start_sector, &read_result, &read_start)?;

    // Write chunk file and update metadata
    if options.dry_run {
        handle_dry_run(chunk_id, &read_result)
    } else {
        write_and_update_chunk(
            chunk_id,
            ctx,
            options,
            existing_meta,
            chunks_dir,
            meta_dir,
            start_sector,
            end_sector,
            &read_result,
            &read_start,
        )
    }
}

/// Calculate sector range for a chunk
fn calculate_sector_range_for_chunk(
    chunk_id: u32,
    sectors_per_chunk: u64,
    total_sectors: u64,
    base_start_sector: u64,
) -> (u64, u64) {
    let chunk_offset = chunk_id as u64 * sectors_per_chunk;
    let chunk_end_offset = ((chunk_id as u64 + 1) * sectors_per_chunk - 1)
        .min(total_sectors.saturating_sub(1));
    let start_sector = base_start_sector + chunk_offset;
    let end_sector = base_start_sector + chunk_end_offset;
    (start_sector, end_sector)
}

/// Read all sectors for a chunk
///
/// Tries bulk read first, falls back to sector-by-sector on failure.
fn read_chunk_sectors(
    ctx: &mut ProcessContext,
    start_sector: u64,
    sector_count: u64,
    expected_bytes: u64,
    timeout: Duration,
    options: &ProcessOptions,
) -> Result<ChunkReadResult> {
    // Try bulk read first (fast path)
    let bulk_result = read_sectors_bulk(ctx.reader, start_sector, sector_count, timeout);

    match bulk_result {
        SectorReadResult::Ok(data) if data.len() as u64 == expected_bytes => {
            // Fast path: got all data
            if options.consistency_check {
                read_with_consistency_check(ctx, start_sector, sector_count, timeout, options)
            } else {
                Ok(ChunkReadResult {
                    data,
                    sectors_ok: sector_count,
                    sectors_failed: 0,
                    failed_sectors: Vec::new(),
                    uncertain_sectors: Vec::new(),
                })
            }
        }
        SectorReadResult::Ok(partial_data) => {
            // Partial read - need sector-by-sector for remaining
            let bulk_sectors = partial_data.len() / ctx.sector_size as usize;
            read_remaining_sectors(
                ctx,
                start_sector,
                sector_count,
                expected_bytes,
                timeout,
                options,
                Some((partial_data, bulk_sectors as u64)),
            )
        }
        SectorReadResult::Timeout => {
            // Bulk timeout - try power cycle, then sector-by-sector
            handle_bulk_failure_and_retry(
                ctx,
                start_sector,
                sector_count,
                expected_bytes,
                timeout,
                options,
                PowerCycleReason::ReadTimeout,
            )
        }
        SectorReadResult::IoError(_) => {
            handle_bulk_failure_and_retry(
                ctx,
                start_sector,
                sector_count,
                expected_bytes,
                timeout,
                options,
                PowerCycleReason::ReadError,
            )
        }
        SectorReadResult::DeviceLost => {
            handle_bulk_failure_and_retry(
                ctx,
                start_sector,
                sector_count,
                expected_bytes,
                timeout,
                options,
                PowerCycleReason::DeviceLost,
            )
        }
    }
}

/// Read all sectors with consistency checking
fn read_with_consistency_check(
    ctx: &mut ProcessContext,
    start_sector: u64,
    sector_count: u64,
    timeout: Duration,
    options: &ProcessOptions,
) -> Result<ChunkReadResult> {
    let expected_bytes = sector_count * ctx.sector_size as u64;
    let mut output = vec![options.fill_byte; expected_bytes as usize];
    let mut ok_count = 0u64;
    let mut fail_count = 0u64;
    let mut failed_sectors = Vec::new();
    let mut uncertain_sectors = Vec::new();

    info!("Running consistency check ({} reads per sector)", options.recovery_config.consistency_reads);

    for sector_idx in 0..sector_count {
        let sector = start_sector + sector_idx;
        let offset = sector_idx as usize * ctx.sector_size as usize;

        let result = read_sector_with_consistency(
            ctx.reader,
            sector,
            timeout,
            options.recovery_config.consistency_reads,
            &mut ctx.variant_store.as_mut(),
            options.pass_number,
        );

        if result.success {
            output[offset..offset + ctx.sector_size as usize]
                .copy_from_slice(&result.data);
            ok_count += 1;
            ctx.throttle.report_success();

            if result.confidence < options.recovery_config.consistency_threshold {
                uncertain_sectors.push(UncertainSector {
                    sector,
                    confidence: result.confidence,
                    variants_saved: result.variants_count,
                    chosen_variant: Some(0),
                });
            }
        } else {
            failed_sectors.push(sector);
            fail_count += 1;
            ctx.throttle.report_error();
        }
        ctx.throttle.after_sector_read();
    }

    if !uncertain_sectors.is_empty() {
        info!(
            "{} sectors with low confidence (< {:.0}%)",
            uncertain_sectors.len(),
            options.recovery_config.consistency_threshold * 100.0
        );
    }

    Ok(ChunkReadResult {
        data: output,
        sectors_ok: ok_count,
        sectors_failed: fail_count,
        failed_sectors,
        uncertain_sectors,
    })
}

/// Read remaining sectors after partial bulk read or bulk failure
fn read_remaining_sectors(
    ctx: &mut ProcessContext,
    start_sector: u64,
    sector_count: u64,
    expected_bytes: u64,
    timeout: Duration,
    options: &ProcessOptions,
    bulk_data: Option<(Vec<u8>, u64)>,
) -> Result<ChunkReadResult> {
    let mut output = vec![options.fill_byte; expected_bytes as usize];
    let mut failed_sectors = Vec::new();
    let mut uncertain_sectors = Vec::new();
    let mut ok_count = 0u64;
    let mut fail_count = 0u64;
    let start_idx: u64;

    // Copy bulk data if we have it
    if let Some((bulk_data, bulk_sectors)) = bulk_data {
        output[..bulk_data.len()].copy_from_slice(&bulk_data);
        ok_count = bulk_sectors;
        start_idx = bulk_sectors;
    } else {
        start_idx = 0;
    }

    // Read remaining sectors individually
    for sector_idx in start_idx..sector_count {
        let sector = start_sector + sector_idx;
        let offset = sector_idx as usize * ctx.sector_size as usize;

        let (success, data, uncertain) = read_single_sector(
            ctx,
            sector,
            timeout,
            options,
        );

        if success {
            if let Some(sector_data) = data {
                output[offset..offset + ctx.sector_size as usize]
                    .copy_from_slice(&sector_data);
            }
            ok_count += 1;
            ctx.throttle.report_success();

            if let Some(u) = uncertain {
                uncertain_sectors.push(u);
            }
        } else {
            failed_sectors.push(sector);
            fail_count += 1;
            ctx.throttle.report_error();
            debug!("Sector {} failed, filled with 0x{:02X}", sector, options.fill_byte);
        }
        ctx.throttle.after_sector_read();
    }

    Ok(ChunkReadResult {
        data: output,
        sectors_ok: ok_count,
        sectors_failed: fail_count,
        failed_sectors,
        uncertain_sectors,
    })
}

/// Handle bulk read failure - attempt power cycle and retry sector-by-sector
fn handle_bulk_failure_and_retry(
    ctx: &mut ProcessContext,
    start_sector: u64,
    sector_count: u64,
    expected_bytes: u64,
    timeout: Duration,
    options: &ProcessOptions,
    reason: PowerCycleReason,
) -> Result<ChunkReadResult> {
    if options.power_cycle_on_error {
        if try_power_cycle(ctx.power_controller, reason, ctx.reader, ctx.logger) {
            info!("Power cycle completed, continuing with sector-by-sector read");
        }
    }

    read_remaining_sectors(
        ctx,
        start_sector,
        sector_count,
        expected_bytes,
        timeout,
        options,
        None,
    )
}

/// Read a single sector with appropriate method (consistency or retry)
fn read_single_sector(
    ctx: &mut ProcessContext,
    sector: u64,
    timeout: Duration,
    options: &ProcessOptions,
) -> (bool, Option<Vec<u8>>, Option<UncertainSector>) {
    if options.consistency_check {
        let result = read_sector_with_consistency(
            ctx.reader,
            sector,
            timeout,
            options.recovery_config.consistency_reads,
            &mut ctx.variant_store.as_mut(),
            options.pass_number,
        );

        let uncertain = if result.success && result.confidence < options.recovery_config.consistency_threshold {
            Some(UncertainSector {
                sector,
                confidence: result.confidence,
                variants_saved: result.variants_count,
                chosen_variant: Some(0),
            })
        } else {
            None
        };

        (result.success, if result.success { Some(result.data) } else { None }, uncertain)
    } else {
        let max_retries = if options.power_cycle_on_error {
            options.recovery_config.max_chunk_retries
        } else {
            0
        };

        let result = read_sector_with_retry(
            ctx.reader,
            sector,
            timeout,
            ctx.power_controller,
            options.power_cycle_on_error,
            ctx.logger,
            max_retries,
        );

        match result {
            SectorReadResult::Ok(data) if data.len() == ctx.sector_size as usize => {
                (true, Some(data), None)
            }
            _ => (false, None, None),
        }
    }
}

/// Log read results
fn log_read_results(
    ctx: &mut ProcessContext,
    start_sector: u64,
    read_result: &ChunkReadResult,
    read_start: &Instant,
) -> Result<()> {
    let duration_ms = read_start.elapsed().as_millis() as u64;

    if read_result.sectors_ok > 0 {
        ctx.logger.log(ForensicEvent::ReadSuccess {
            sector_start: start_sector,
            sector_count: read_result.sectors_ok,
            duration_ms,
            bytes_read: read_result.sectors_ok * ctx.sector_size as u64,
            timestamp: Utc::now(),
        })?;
    }

    if read_result.sectors_failed > 0 {
        ctx.logger.log(ForensicEvent::ReadFailure {
            sector_start: start_sector,
            sector_count: read_result.sectors_failed,
            error: format!("{} sectors unreadable", read_result.sectors_failed),
            duration_ms,
            timestamp: Utc::now(),
        })?;

        warn!(
            "{} sectors OK, {} sectors failed (filled with fill byte)",
            read_result.sectors_ok, read_result.sectors_failed
        );
    }

    Ok(())
}

/// Handle dry run - don't write anything
fn handle_dry_run(chunk_id: u32, read_result: &ChunkReadResult) -> Result<ChunkProcessResult> {
    let status = if read_result.sectors_failed == 0 {
        ChunkStatus::Complete
    } else {
        ChunkStatus::Partial
    };

    debug!("Dry run: would write {} bytes for chunk {}", read_result.data.len(), chunk_id);

    Ok(ChunkProcessResult {
        status,
        sectors_read: read_result.sectors_ok,
        sectors_failed: read_result.sectors_failed,
        bytes_written: 0,
        checksum: None,
    })
}

/// Write chunk file and update metadata
fn write_and_update_chunk(
    chunk_id: u32,
    ctx: &mut ProcessContext,
    options: &ProcessOptions,
    existing_meta: &ChunkMeta,
    chunks_dir: &Path,
    meta_dir: &Path,
    start_sector: u64,
    end_sector: u64,
    read_result: &ChunkReadResult,
    read_start: &Instant,
) -> Result<ChunkProcessResult> {
    // Calculate chunk path
    let chunk_relative = chunk_relative_path(
        chunk_id,
        start_sector,
        end_sector,
        ctx.chunks_per_directory,
    );
    let chunk_path = chunks_dir.join(&chunk_relative);

    // Create subdirectory if needed
    if ctx.chunks_per_directory > 0 {
        if let Some(parent) = chunk_path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("Failed to create chunk subdirectory: {:?}", parent))?;
        }
    }

    // Merge with existing data
    let merge_result = merge_chunk_data(
        chunk_id,
        &chunk_path,
        &read_result.data,
        read_result.sectors_ok,
        ctx.sector_size,
        options.merge_strategy,
    )?;

    let final_data = merge_result.data;
    let _final_sectors_ok = read_result.sectors_ok.max(merge_result.sectors_ok);
    let final_bytes = final_data.len() as u64;
    let is_complete = read_result.sectors_failed == 0 && read_result.failed_sectors.is_empty();

    // Determine if we should write
    let should_write = should_write_chunk(&chunk_path, final_bytes, is_complete);

    let bytes_written = if should_write || matches!(merge_result.source, crate::recovery::MergeSource::Merged) {
        write_chunk_file(&chunk_path, &final_data)?
    } else {
        fs::metadata(&chunk_path).map(|m| m.len()).unwrap_or(0)
    };

    debug!(
        "Chunk {}: merged data ({:?}), {} bytes",
        chunk_id, merge_result.source, bytes_written
    );

    // Update metadata
    let status = update_metadata(
        chunk_id,
        existing_meta,
        meta_dir,
        start_sector,
        end_sector,
        read_result,
        read_start,
        options.pass_number,
        &final_data,
    )?;

    // Compute checksum for result
    let checksum = compute_checksum(&read_result.data);

    Ok(ChunkProcessResult {
        status,
        sectors_read: read_result.sectors_ok,
        sectors_failed: read_result.sectors_failed,
        bytes_written,
        checksum,
    })
}

/// Check if we should write the chunk file
fn should_write_chunk(chunk_path: &Path, new_bytes: u64, is_complete: bool) -> bool {
    if !chunk_path.exists() {
        return true;
    }

    let existing_size = fs::metadata(chunk_path).map(|m| m.len()).unwrap_or(0);
    new_bytes > existing_size || is_complete
}

/// Write chunk data to file
fn write_chunk_file(chunk_path: &Path, data: &[u8]) -> Result<u64> {
    let mut file = File::create(chunk_path)
        .with_context(|| format!("Failed to create chunk file: {:?}", chunk_path))?;

    file.write_all(data)
        .with_context(|| format!("Failed to write chunk file: {:?}", chunk_path))?;

    file.sync_all()
        .with_context(|| "Failed to sync chunk file")?;

    // Verify written size
    let written_size = fs::metadata(chunk_path).map(|m| m.len()).unwrap_or(0);

    if written_size != data.len() as u64 {
        warn!(
            "Write verification failed - wrote {} but file is {} bytes",
            data.len(), written_size
        );
    }

    Ok(written_size)
}

/// Update chunk metadata
fn update_metadata(
    chunk_id: u32,
    existing_meta: &ChunkMeta,
    meta_dir: &Path,
    start_sector: u64,
    end_sector: u64,
    read_result: &ChunkReadResult,
    read_start: &Instant,
    pass_number: u8,
    final_data: &[u8],
) -> Result<ChunkStatus> {
    let mut new_meta = ChunkMeta::new(chunk_id, start_sector, end_sector);

    new_meta.status = if read_result.sectors_failed == 0 {
        ChunkStatus::Complete
    } else if read_result.sectors_ok > 0 {
        ChunkStatus::Partial
    } else {
        ChunkStatus::Failed
    };

    new_meta.sectors_ok = read_result.sectors_ok;
    new_meta.read_times_ms.push(read_start.elapsed().as_millis() as u64);
    new_meta.completed_in_pass = if new_meta.status == ChunkStatus::Complete {
        Some(pass_number)
    } else {
        None
    };
    new_meta.sectors_failed = read_result.failed_sectors.clone();
    new_meta.sectors_uncertain = read_result.uncertain_sectors.clone();

    // Merge with existing metadata
    let merged_meta = merge_chunk_meta(existing_meta, &new_meta);

    // Compute checksum for complete chunks
    let status = if merged_meta.status == ChunkStatus::Complete {
        let mut hasher = Sha256::new();
        hasher.update(final_data);
        let hash: [u8; 32] = hasher.finalize().into();

        let mut final_meta = merged_meta.clone();
        final_meta.checksum = Some(hash);
        final_meta.completed_at = Some(Utc::now());
        save_chunk_meta(&final_meta, meta_dir)?;
        final_meta.status
    } else {
        save_chunk_meta(&merged_meta, meta_dir)?;
        merged_meta.status
    };

    debug!("Chunk {} processed: status={:?}", chunk_id, status);

    Ok(status)
}

/// Compute SHA256 checksum of data
fn compute_checksum(data: &[u8]) -> Option<String> {
    if data.is_empty() {
        return None;
    }

    let mut hasher = Sha256::new();
    hasher.update(data);
    let hash = hasher.finalize();
    Some(hash.iter().map(|b| format!("{:02x}", b)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calculate_sector_range_for_chunk() {
        let (start, end) = calculate_sector_range_for_chunk(0, 1000, 5000, 0);
        assert_eq!(start, 0);
        assert_eq!(end, 999);

        let (start, end) = calculate_sector_range_for_chunk(1, 1000, 5000, 0);
        assert_eq!(start, 1000);
        assert_eq!(end, 1999);

        // Last partial chunk
        let (start, end) = calculate_sector_range_for_chunk(4, 1000, 4500, 0);
        assert_eq!(start, 4000);
        assert_eq!(end, 4499);
    }

    #[test]
    fn test_compute_checksum() {
        let data = b"hello world";
        let checksum = compute_checksum(data);
        assert!(checksum.is_some());
        assert_eq!(checksum.unwrap().len(), 64); // SHA256 hex is 64 chars

        let empty_checksum = compute_checksum(&[]);
        assert!(empty_checksum.is_none());
    }

    #[test]
    fn test_should_write_chunk_new_file() {
        use tempfile::TempDir;
        let temp = TempDir::new().unwrap();
        let path = temp.path().join("nonexistent.bin");

        assert!(should_write_chunk(&path, 1000, false));
        assert!(should_write_chunk(&path, 1000, true));
    }
}
