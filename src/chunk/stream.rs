//! Stream subcommand - stream chunks to stdout for piping to compression/network/dd

use anyhow::{bail, Context, Result};
use std::io::{self, BufWriter, Write};
use std::path::Path;

use super::reader::{ChunkReader, FailedSectorStrategy};

/// Options for the stream command
pub struct StreamOptions {
    /// Fill byte for failed/missing sectors
    pub fill_byte: u8,
    /// Use pattern fill instead of fill byte
    pub fill_pattern: bool,
    /// Error on missing chunks instead of filling
    pub strict: bool,
    /// Write progress to stderr
    pub show_progress: bool,
    /// Buffer size for output (in bytes)
    pub buffer_size: usize,
    /// Skip warning for partial disk recovery
    pub force: bool,
}

impl Default for StreamOptions {
    fn default() -> Self {
        Self {
            fill_byte: 0x00,
            fill_pattern: false,
            strict: false,
            show_progress: false,
            buffer_size: 1024 * 1024, // 1MB
            force: false,
        }
    }
}

/// Result of a stream operation
pub struct StreamResult {
    pub bytes_written: u64,
    pub chunks_processed: u32,
}

/// Stream all chunks to stdout
///
/// Handles SIGPIPE gracefully by stopping on BrokenPipe errors.
pub fn stream(output_dir: &Path, options: StreamOptions) -> Result<StreamResult> {
    let mut reader = ChunkReader::open(output_dir)
        .context("Failed to open recovery directory")?;

    // Check for partial disk recovery
    let range_info = reader.range_info();
    if range_info.is_partial() && !options.force {
        eprintln!();
        eprintln!("WARNING: This is a PARTIAL disk recovery!");
        eprintln!("  Recovery range: sectors {} - {}",
            range_info.start_sector, range_info.end_sector);
        if let Some(device_total) = range_info.device_total_sectors {
            eprintln!("  Device total:   {} sectors", device_total);
            let coverage = (range_info.range_sectors() as f64 / device_total as f64) * 100.0;
            eprintln!("  Coverage:       {:.1}%", coverage);
        }
        eprintln!();
        eprintln!("The streamed data will NOT contain the full disk.");
        eprintln!("Use --force to proceed anyway.");
        eprintln!();
        bail!("Partial disk recovery detected. Use --force to proceed.");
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

    let total_chunks = reader.total_chunks();
    let total_bytes = reader.total_bytes();

    // Use stdout with buffering
    let stdout = io::stdout();
    let stdout_lock = stdout.lock();
    let mut writer = BufWriter::with_capacity(options.buffer_size, stdout_lock);

    let mut result = StreamResult {
        bytes_written: 0,
        chunks_processed: 0,
    };

    // Write progress to stderr if requested
    if options.show_progress {
        eprintln!("Streaming {} bytes from {} chunks...", total_bytes, total_chunks);
    }

    // Process each chunk
    for chunk_id in 0..total_chunks {
        let data = reader.read_chunk(chunk_id)
            .with_context(|| format!("Failed to read chunk {}", chunk_id))?;

        // Handle SIGPIPE (broken pipe) gracefully
        match writer.write_all(&data) {
            Ok(_) => {
                result.bytes_written += data.len() as u64;
                result.chunks_processed += 1;

                if options.show_progress && (chunk_id + 1) % 10 == 0 {
                    eprintln!(
                        "Progress: {}/{} chunks ({:.1}%)",
                        chunk_id + 1,
                        total_chunks,
                        (result.bytes_written as f64 / total_bytes as f64) * 100.0
                    );
                }
            }
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
                // Downstream consumer closed the pipe - this is normal
                if options.show_progress {
                    eprintln!("Pipe closed after {} bytes", result.bytes_written);
                }
                break;
            }
            Err(e) => {
                return Err(e).context("Failed to write to stdout");
            }
        }
    }

    // Flush the buffer
    match writer.flush() {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => {
            // Ignore broken pipe on flush
        }
        Err(e) => {
            return Err(e).context("Failed to flush stdout");
        }
    }

    if options.show_progress {
        eprintln!("Stream complete: {} bytes written", result.bytes_written);
    }

    Ok(result)
}

/// Stream to an arbitrary writer (useful for testing)
pub fn stream_to_writer<W: Write>(
    output_dir: &Path,
    writer: &mut W,
    options: StreamOptions,
) -> Result<StreamResult> {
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

    let total_chunks = reader.total_chunks();

    let mut result = StreamResult {
        bytes_written: 0,
        chunks_processed: 0,
    };

    for chunk_id in 0..total_chunks {
        let data = reader.read_chunk(chunk_id)
            .with_context(|| format!("Failed to read chunk {}", chunk_id))?;

        writer.write_all(&data)
            .with_context(|| format!("Failed to write chunk {}", chunk_id))?;

        result.bytes_written += data.len() as u64;
        result.chunks_processed += 1;
    }

    writer.flush().context("Failed to flush output")?;

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_options() {
        let opts = StreamOptions::default();
        assert_eq!(opts.fill_byte, 0x00);
        assert!(!opts.fill_pattern);
        assert!(!opts.strict);
        assert!(!opts.show_progress);
        assert_eq!(opts.buffer_size, 1024 * 1024);
    }
}
