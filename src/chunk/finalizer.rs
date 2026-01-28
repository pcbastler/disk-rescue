//! Chunk finalization - merging chunks into final image
//!
//! Creates the final disk image with optional verification and checksumming.

use anyhow::{bail, Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use sha2::{Sha256, Digest};
use std::fs::{self, File};
use std::io::{self, BufRead, Write, Seek, SeekFrom};
use std::path::Path;
use tracing::{info, warn};

use crate::chunk::{ChunkReader, FailedSectorStrategy};
use crate::chunk::reader::RecoveryRangeInfo;
use crate::recovery::{VerifyOptions, verify_chunks};

/// Options for finalization
#[derive(Debug, Clone)]
pub struct FinalizeOptions {
    /// Fill byte for missing/failed sectors
    pub fill_byte: u8,
    /// Create sparse output file
    pub sparse: bool,
    /// Verify chunks before merging
    pub verify: bool,
    /// Show progress
    pub show_progress: bool,
    /// Skip confirmation prompt for partial disk recovery
    pub force: bool,
}

impl Default for FinalizeOptions {
    fn default() -> Self {
        Self {
            fill_byte: 0x00,
            sparse: false,
            verify: false,
            show_progress: true,
            force: false,
        }
    }
}

/// Result of finalization
#[derive(Debug)]
pub struct FinalizeResult {
    pub bytes_written: u64,
    pub chunks_processed: u32,
    pub checksum: [u8; 32],
    pub verification_passed: Option<bool>,
    /// Recovery range information (for partial disk warning)
    pub range_info: RecoveryRangeInfo,
}

/// Ask the user for confirmation
fn ask_confirmation(prompt: &str) -> Result<bool> {
    print!("{} [y/N]: ", prompt);
    io::stdout().flush()?;

    let stdin = io::stdin();
    let mut line = String::new();
    stdin.lock().read_line(&mut line)?;

    let answer = line.trim().to_lowercase();
    Ok(answer == "y" || answer == "yes" || answer == "ja" || answer == "j")
}

/// Finalize recovery by merging chunks into a final disk image
pub fn finalize(output_dir: &Path, output_path: &Path, options: FinalizeOptions) -> Result<FinalizeResult> {
    // Step 0: Check for partial disk recovery
    let reader_for_check = ChunkReader::open(output_dir)
        .context("Failed to open recovery directory")?;
    let range_info = reader_for_check.range_info().clone();
    drop(reader_for_check);

    if range_info.is_partial() && !options.force {
        println!();
        println!("WARNING: This is a PARTIAL disk recovery!");
        println!("  Recovery range: sectors {} - {}",
            range_info.start_sector, range_info.end_sector);
        if let Some(device_total) = range_info.device_total_sectors {
            println!("  Device total:   {} sectors", device_total);
            let coverage = (range_info.range_sectors() as f64 / device_total as f64) * 100.0;
            println!("  Coverage:       {:.1}%", coverage);
        }
        println!();
        println!("The output image will NOT contain the full disk.");
        println!("Sector addresses in the image start at 0, not at {}.", range_info.start_sector);
        println!();

        if !ask_confirmation("Continue anyway?")? {
            bail!("Aborted by user");
        }
        println!();
    }

    // Step 1: Optionally verify chunks
    let verification_passed = if options.verify {
        info!("Verifying chunks before finalization...");
        let verify_opts = VerifyOptions {
            chunk: None,
            update_checksums: false,
            show_progress: options.show_progress,
        };
        let verify_result = verify_chunks(output_dir, verify_opts)?;

        if verify_result.chunks_missing > 0 || verify_result.chunks_checksum_mismatch > 0 {
            warn!(
                "Verification issues: {} missing, {} checksum errors",
                verify_result.chunks_missing, verify_result.chunks_checksum_mismatch
            );
            Some(false)
        } else {
            info!("Verification passed: {} chunks OK", verify_result.chunks_ok);
            Some(true)
        }
    } else {
        None
    };

    // Step 2: Open chunk reader
    let mut reader = ChunkReader::open(output_dir)
        .context("Failed to open recovery directory")?;

    // Set fill strategy
    reader.set_failed_strategy(FailedSectorStrategy::FillByte(options.fill_byte));

    let total_bytes = reader.total_bytes();
    let stats = reader.statistics();
    let total_chunks = stats.total_chunks;

    info!("Creating final image: {} bytes from {} chunks", total_bytes, total_chunks);

    // Step 3: Create output file
    let mut file = File::create(output_path)
        .with_context(|| format!("Failed to create output file: {:?}", output_path))?;

    // Pre-allocate file size for better performance
    if !options.sparse {
        file.set_len(total_bytes)?;
    }

    // Step 4: Write chunks with progress and compute checksum
    let progress = if options.show_progress {
        let pb = ProgressBar::new(total_bytes);
        pb.set_style(
            ProgressStyle::default_bar()
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {bytes}/{total_bytes} ({eta})")
                .unwrap()
                .progress_chars("#>-"),
        );
        Some(pb)
    } else {
        None
    };

    let mut hasher = Sha256::new();
    let mut bytes_written = 0u64;
    let mut chunks_processed = 0u32;

    // Process each chunk in order
    for chunk_id in 0..reader.statistics().total_chunks {
        let data = reader.read_chunk(chunk_id)?;

        // Update checksum
        hasher.update(&data);

        // Handle sparse file creation
        if options.sparse && is_all_zeros(&data) {
            // Skip writing, just seek ahead
            file.seek(SeekFrom::Current(data.len() as i64))?;
        } else {
            file.write_all(&data)?;
        }

        bytes_written += data.len() as u64;
        chunks_processed += 1;

        if let Some(ref pb) = progress {
            pb.set_position(bytes_written);
        }
    }

    if let Some(pb) = progress {
        pb.finish_with_message("Complete");
    }

    // Sync to disk
    file.sync_all()?;

    // Step 5: Compute final checksum
    let checksum_result = hasher.finalize();
    let mut checksum = [0u8; 32];
    checksum.copy_from_slice(&checksum_result);

    // Step 6: Write checksum file
    let checksum_path = output_path.with_extension("raw.sha256");
    let checksum_hex: String = checksum.iter().map(|b| format!("{:02x}", b)).collect();
    let checksum_content = format!("{}  {}\n",
        checksum_hex,
        output_path.file_name().unwrap_or_default().to_string_lossy()
    );
    fs::write(&checksum_path, checksum_content)?;
    info!("Checksum written to {:?}", checksum_path);

    Ok(FinalizeResult {
        bytes_written,
        chunks_processed,
        checksum,
        verification_passed,
        range_info,
    })
}

/// Check if a buffer contains only zeros (for sparse file optimization)
fn is_all_zeros(data: &[u8]) -> bool {
    // Check in chunks for better performance
    const CHUNK_SIZE: usize = 64;
    data.chunks(CHUNK_SIZE).all(|chunk| {
        chunk.iter().all(|&b| b == 0)
    })
}

/// Print finalization summary
pub fn print_finalize_summary(result: &FinalizeResult, output_path: &Path) {
    println!();
    println!("Finalization Complete!");
    println!("======================");
    println!("Output:         {:?}", output_path);
    println!("Size:           {} bytes ({:.2} GB)",
        result.bytes_written,
        result.bytes_written as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("Chunks:         {}", result.chunks_processed);
    println!("Checksum:       {}", result.checksum.iter().map(|b| format!("{:02x}", b)).collect::<String>());

    if let Some(passed) = result.verification_passed {
        if passed {
            println!("Verification:   PASSED");
        } else {
            println!("Verification:   FAILED (some issues detected)");
        }
    }

    // Show partial recovery info
    if result.range_info.is_partial() {
        println!();
        println!("Note: This is a PARTIAL image (sectors {}-{})",
            result.range_info.start_sector, result.range_info.end_sector);
        if let Some(device_total) = result.range_info.device_total_sectors {
            let coverage = (result.range_info.range_sectors() as f64 / device_total as f64) * 100.0;
            println!("      Coverage: {:.1}% of {} total sectors", coverage, device_total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_all_zeros() {
        assert!(is_all_zeros(&[0, 0, 0, 0]));
        assert!(!is_all_zeros(&[0, 1, 0, 0]));
        assert!(is_all_zeros(&vec![0u8; 1024]));
    }
}
