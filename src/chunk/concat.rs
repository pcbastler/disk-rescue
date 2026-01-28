//! Concat subcommand - fast sequential concatenation into a single raw image file

use anyhow::{Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use super::reader::{ChunkReader, FailedSectorStrategy};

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
}

impl Default for ConcatOptions {
    fn default() -> Self {
        Self {
            fill_byte: 0x00,
            fill_pattern: false,
            strict: false,
            show_progress: true,
            buffer_size: 1024 * 1024, // 1MB
        }
    }
}

/// Result of a concat operation
pub struct ConcatResult {
    pub bytes_written: u64,
    pub chunks_processed: u32,
    pub chunks_missing: u32,
    pub sectors_filled: u64,
}

/// Concatenate all chunks into a single output file
pub fn concat(
    output_dir: &Path,
    output_path: &Path,
    options: ConcatOptions,
) -> Result<ConcatResult> {
    let mut reader = ChunkReader::open(output_dir)
        .context("Failed to open recovery directory")?;

    // Set the failed sector strategy
    let strategy = if options.strict {
        FailedSectorStrategy::Error
    } else if options.fill_pattern {
        FailedSectorStrategy::FillPattern
    } else {
        FailedSectorStrategy::FillByte(options.fill_byte)
    };
    reader.set_failed_strategy(strategy);

    // Get statistics for progress reporting
    let stats = reader.statistics();
    let total_bytes = reader.total_bytes();
    let total_chunks = reader.total_chunks();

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
    };

    // Process each chunk
    for chunk_id in 0..total_chunks {
        let data = reader.read_chunk(chunk_id)
            .with_context(|| format!("Failed to read chunk {}", chunk_id))?;

        writer.write_all(&data)
            .with_context(|| format!("Failed to write chunk {} to output", chunk_id))?;

        result.bytes_written += data.len() as u64;
        result.chunks_processed += 1;

        if let Some(ref pb) = progress {
            pb.set_position(result.bytes_written);
            pb.set_message(format!("Chunk {}/{}", chunk_id + 1, total_chunks));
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
