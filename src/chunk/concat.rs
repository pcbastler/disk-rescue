//! Concat subcommand - fast sequential concatenation into a single raw image file

use anyhow::{bail, Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use std::fs::File;
use std::io::{self, BufRead, BufWriter, Write};
use std::path::Path;

use super::reader::{ChunkReader, ContiguousRegion, FailedSectorStrategy, GapInfo, RecoveryRangeInfo};

/// Strategy for handling gaps between chunk regions
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GapStrategy {
    /// Error if gaps are detected (default)
    #[default]
    Error,
    /// Fill gaps with fill byte
    Fill,
    /// Only output a specific region (1-based index)
    Region(u32),
}

/// Options for the concat command
pub struct ConcatOptions {
    /// Fill byte for failed/missing sectors
    pub fill_byte: u8,
    /// Use pattern fill instead of fill byte
    pub fill_pattern: bool,
    /// Error on missing chunks instead of filling
    pub strict: bool,
    /// Show progress bar
    pub show_progress: bool,
    /// Buffer size for output (in bytes)
    pub buffer_size: usize,
    /// Skip the partial recovery confirmation prompt
    pub force: bool,
    /// Strategy for handling gaps between regions
    pub gap_strategy: GapStrategy,
}

impl Default for ConcatOptions {
    fn default() -> Self {
        Self {
            fill_byte: 0x00,
            fill_pattern: false,
            strict: false,
            show_progress: true,
            buffer_size: 1024 * 1024, // 1MB
            force: false,
            gap_strategy: GapStrategy::Error,
        }
    }
}

/// Result of a concat operation
pub struct ConcatResult {
    pub bytes_written: u64,
    pub chunks_processed: u32,
    pub chunks_missing: u32,
    pub sectors_filled: u64,
    /// Recovery range information (for partial disk warning)
    pub range_info: RecoveryRangeInfo,
    /// If only a specific region was output
    pub region_output: Option<ContiguousRegion>,
    /// Gap info if gaps were detected
    pub gap_info: Option<GapInfo>,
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

/// Print gap warning
fn print_gap_warning(gap_info: &GapInfo) {
    println!();
    println!("ERROR: Non-contiguous recovery detected!");
    println!();
    println!("Found {} separate regions with {} gap(s):", gap_info.regions.len(), gap_info.gaps.len());
    println!();

    for region in &gap_info.regions {
        println!("  Region {}: Chunks {}-{} (sectors {}-{})",
            region.region_id,
            region.first_chunk,
            region.last_chunk,
            region.start_sector,
            region.end_sector);
        println!("            {} chunks, {:.2} MB",
            region.chunk_count,
            region.total_bytes as f64 / (1024.0 * 1024.0));
    }

    println!();
    println!("Gaps:");
    for (i, gap) in gap_info.gaps.iter().enumerate() {
        println!("  Gap {}: Chunks {}-{} MISSING ({} chunks, {} sectors)",
            i + 1,
            gap.start_chunk,
            gap.end_chunk,
            gap.missing_chunks,
            gap.missing_sectors);
    }

    println!();
    println!("Options:");
    println!("  --fill-gaps       Fill gaps with fill byte (creates continuous image)");
    println!("  --region N        Output only region N (1, 2, 3, ...)");
    println!();
}

/// Concatenate all chunks into a single output file
pub fn concat(
    output_dir: &Path,
    output_path: &Path,
    options: ConcatOptions,
) -> Result<ConcatResult> {
    let mut reader = ChunkReader::open(output_dir)
        .context("Failed to open recovery directory")?;

    // Check for gaps between chunks
    let gap_info = reader.gap_info();
    let selected_region: Option<ContiguousRegion>;

    if let Some(ref info) = gap_info {
        match options.gap_strategy {
            GapStrategy::Error => {
                print_gap_warning(info);
                bail!("Cannot create image: non-contiguous recovery with gaps");
            }
            GapStrategy::Fill => {
                println!();
                println!("WARNING: Filling {} gap(s) with fill byte 0x{:02X}",
                    info.gaps.len(), options.fill_byte);
                println!();
                selected_region = None;
            }
            GapStrategy::Region(n) => {
                if n == 0 || n as usize > info.regions.len() {
                    print_gap_warning(info);
                    bail!("Invalid region number {}. Valid: 1-{}", n, info.regions.len());
                }
                selected_region = Some(info.regions[n as usize - 1].clone());
                println!();
                println!("Outputting only Region {} (chunks {}-{})",
                    n,
                    selected_region.as_ref().unwrap().first_chunk,
                    selected_region.as_ref().unwrap().last_chunk);
                println!();
            }
        }
    } else {
        selected_region = None;
    }

    // Check for partial disk recovery
    let range_info = reader.range_info().clone();
    if range_info.is_partial() && !options.force && selected_region.is_none() {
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

    // Set the failed sector strategy
    let strategy = if options.strict {
        FailedSectorStrategy::Error
    } else if options.fill_pattern {
        FailedSectorStrategy::FillPattern
    } else {
        FailedSectorStrategy::FillByte(options.fill_byte)
    };
    reader.set_failed_strategy(strategy);

    // Determine chunks to process
    let (chunks_to_process, total_bytes): (Vec<u32>, u64) = if let Some(ref region) = selected_region {
        let chunks: Vec<u32> = (region.first_chunk..=region.last_chunk).collect();
        (chunks, region.total_bytes)
    } else {
        let chunks: Vec<u32> = (0..reader.total_chunks()).collect();
        (chunks, reader.total_bytes())
    };

    // Get statistics for progress reporting
    let stats = reader.statistics();
    let total_chunks = chunks_to_process.len() as u32;

    // Create output file
    let output_file = File::create(output_path)
        .with_context(|| format!("Failed to create output file: {:?}", output_path))?;

    // Pre-allocate the file if possible (improves performance on some filesystems)
    #[cfg(unix)]
    {
        let _ = output_file.set_len(total_bytes);
    }

    let mut writer = BufWriter::with_capacity(options.buffer_size, output_file);

    // Set up progress bar
    let progress = if options.show_progress {
        let pb = ProgressBar::new(total_bytes);
        pb.set_style(
            ProgressStyle::default_bar()
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {bytes}/{total_bytes} ({bytes_per_sec}) {msg}")
                .unwrap()
                .progress_chars("#>-"),
        );
        pb.set_message("Concatenating chunks...");
        Some(pb)
    } else {
        None
    };

    let mut result = ConcatResult {
        bytes_written: 0,
        chunks_processed: 0,
        chunks_missing: stats.missing_chunks,
        sectors_filled: stats.sectors_missing + stats.sectors_failed,
        range_info,
        region_output: selected_region,
        gap_info,
    };

    // Process each chunk
    for (i, &chunk_id) in chunks_to_process.iter().enumerate() {
        let data = reader.read_chunk(chunk_id)
            .with_context(|| format!("Failed to read chunk {}", chunk_id))?;

        writer.write_all(&data)
            .with_context(|| format!("Failed to write chunk {} to output", chunk_id))?;

        result.bytes_written += data.len() as u64;
        result.chunks_processed += 1;

        if let Some(ref pb) = progress {
            pb.set_position(result.bytes_written);
            pb.set_message(format!("Chunk {}/{}", i + 1, total_chunks));
        }
    }

    // Flush and finish
    writer.flush().context("Failed to flush output file")?;

    if let Some(pb) = progress {
        pb.finish_with_message("Complete");
    }

    Ok(result)
}

/// Print a summary of the concat operation
pub fn print_concat_summary(result: &ConcatResult, output_path: &Path) {
    println!();
    println!("Concatenation complete:");
    println!("  Output file: {:?}", output_path);
    println!("  Bytes written: {} ({:.2} GB)",
        result.bytes_written,
        result.bytes_written as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("  Chunks processed: {}", result.chunks_processed);

    if result.chunks_missing > 0 {
        println!("  Chunks missing (filled): {}", result.chunks_missing);
    }
    if result.sectors_filled > 0 {
        println!("  Sectors filled: {}", result.sectors_filled);
    }

    // Show region info if only a specific region was output
    if let Some(ref region) = result.region_output {
        println!();
        println!("  Region {} only: chunks {}-{} (sectors {}-{})",
            region.region_id,
            region.first_chunk,
            region.last_chunk,
            region.start_sector,
            region.end_sector);
    } else if let Some(ref gap_info) = result.gap_info {
        // Gaps were filled
        println!();
        println!("  Note: {} gap(s) were filled", gap_info.gaps.len());
    }

    // Show partial recovery info
    if result.range_info.is_partial() && result.region_output.is_none() {
        println!();
        println!("  Note: This is a PARTIAL image (sectors {}-{})",
            result.range_info.start_sector, result.range_info.end_sector);
        if let Some(device_total) = result.range_info.device_total_sectors {
            let coverage = (result.range_info.range_sectors() as f64 / device_total as f64) * 100.0;
            println!("         Coverage: {:.1}% of {} total sectors", coverage, device_total);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_options() {
        let opts = ConcatOptions::default();
        assert_eq!(opts.fill_byte, 0x00);
        assert!(!opts.fill_pattern);
        assert!(!opts.strict);
        assert!(opts.show_progress);
        assert_eq!(opts.buffer_size, 1024 * 1024);
    }
}
