//! Concat command - concatenate chunks into a single raw image file

use anyhow::Result;
use std::path::PathBuf;
use tracing::info;

use crate::cli::{load_session, get_fill_byte};
use crate::chunk::{self, ConcatOptions, GapStrategy};

pub fn run(
    directory: Option<PathBuf>,
    output: PathBuf,
    fill_byte: Option<String>,
    fill_pattern: bool,
    strict: bool,
    no_progress: bool,
    force: bool,
    fill_gaps: bool,
    region: Option<u32>,
) -> Result<()> {
    let session = load_session(directory)?;

    info!("Concatenating chunks from {:?}", session.output_dir);

    let fill_byte = get_fill_byte(fill_byte.as_deref(), Some(&session))?;

    // Determine gap strategy
    let gap_strategy = if let Some(n) = region {
        GapStrategy::Region(n)
    } else if fill_gaps {
        GapStrategy::Fill
    } else {
        GapStrategy::Error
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

    let result = chunk::concat(&session.output_dir, &output, options)?;
    chunk::print_concat_summary(&result, &output);

    Ok(())
}
