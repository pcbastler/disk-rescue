//! Finalize command - merge chunks into final disk image

use anyhow::Result;
use std::path::PathBuf;
use tracing::info;

use crate::cli::{load_session, get_fill_byte};
use crate::chunk::{self, FinalizeOptions};

pub fn run(
    directory: Option<PathBuf>,
    output: PathBuf,
    fill_byte: Option<String>,
    sparse: bool,
    verify: bool,
    force: bool,
) -> Result<()> {
    let session = load_session(directory)?;

    info!("Finalizing recovery in {:?}", session.output_dir);

    let fill_byte = get_fill_byte(fill_byte.as_deref(), Some(&session))?;

    let options = FinalizeOptions {
        fill_byte,
        sparse,
        verify,
        show_progress: true,
        force,
    };

    let result = chunk::finalize(&session.output_dir, &output, options)?;
    chunk::print_finalize_summary(&result, &output);

    Ok(())
}
