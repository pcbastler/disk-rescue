//! Sector reading functions
//!
//! Small, focused functions for reading sectors from a device.
//! Each function does one thing well.

use std::time::{Duration, Instant};
use chrono::Utc;
use tracing::{debug, warn};

use crate::device::{SectorReader, SectorReadResult};
use crate::logging::{ForensicEvent, ForensicLogger};
use crate::power::{PowerController, PowerCycleReason};
use crate::recovery::VariantStore;

/// Result of reading a sector with consistency checking
#[derive(Debug)]
pub struct ConsistencyReadResult {
    /// The chosen data for this sector
    pub data: Vec<u8>,
    /// Whether the sector was successfully read
    pub success: bool,
    /// Confidence level (0.0 - 1.0)
    pub confidence: f32,
    /// Number of unique variants seen
    pub variants_count: u8,
    /// All variants if they differed
    pub variants: Option<Vec<Vec<u8>>>,
}

/// Read a single sector with timeout
///
/// Simplest read operation - single attempt with timeout.
pub fn read_sector_with_timeout(
    reader: &mut SectorReader,
    sector: u64,
    timeout: Duration,
) -> SectorReadResult {
    reader.read_sectors_with_timeout(sector, 1, timeout)
}

/// Read sectors in bulk with timeout
///
/// Reads multiple sectors at once. Returns partial data if some sectors fail.
pub fn read_sectors_bulk(
    reader: &mut SectorReader,
    start_sector: u64,
    count: u64,
    timeout: Duration,
) -> SectorReadResult {
    reader.read_sectors_with_timeout(start_sector, count, timeout)
}

/// Read a single sector with retry after power cycle
///
/// On failure, attempts power cycle and retry up to max_retries times.
pub fn read_sector_with_retry(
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
pub fn read_sector_with_consistency(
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

/// Perform a power cycle if controller is available and cycling is enabled
///
/// Returns true if power cycle was performed and device returned.
pub fn try_power_cycle(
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

    tracing::info!("Initiating power cycle due to {:?}", reason);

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
                tracing::info!(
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_consistency_result_default() {
        let result = ConsistencyReadResult {
            data: vec![],
            success: false,
            confidence: 0.0,
            variants_count: 0,
            variants: None,
        };
        assert!(!result.success);
        assert_eq!(result.confidence, 0.0);
    }
}
