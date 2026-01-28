//! Stream command - stream chunks to stdout for piping

use anyhow::Result;
use std::path::PathBuf;

use crate::cli::{load_session, get_fill_byte, parse_size};
use crate::chunk::{self, StreamOptions};

pub fn run(
    directory: Option<PathBuf>,
    fill_byte: Option<String>,
    fill_pattern: bool,
    strict: bool,
    progress: bool,
    buffer_size: String,
    force: bool,
) -> Result<()> {
    let session = load_session(directory)?;

    let fill_byte = get_fill_byte(fill_byte.as_deref(), Some(&session))?;
    let buffer_size = parse_size(&buffer_size)?;

    let options = StreamOptions {
        fill_byte,
        fill_pattern,
        strict,
        show_progress: progress,
        buffer_size,
        force,
    };

    let result = chunk::stream(&session.output_dir, options)?;

    if progress {
        eprintln!("Streamed {} bytes from {} chunks",
            result.bytes_written,
            result.chunks_processed);
    }

    Ok(())
}
