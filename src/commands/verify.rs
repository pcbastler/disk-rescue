//! Verify command - verify chunk integrity

use anyhow::Result;
use std::path::PathBuf;
use tracing::info;

use crate::cli::load_session;
use crate::recovery::{VerifyOptions, verify_chunks, print_verify_summary};

pub fn run(directory: Option<PathBuf>, chunk: Option<u32>, fix: bool) -> Result<()> {
    let session = load_session(directory)?;

    info!("Verifying chunks in {:?}", session.output_dir);

    let options = VerifyOptions {
        chunk,
        update_checksums: fix,
        show_progress: true,
    };

    let result = verify_chunks(&session.output_dir, options)?;
    print_verify_summary(&result);

    Ok(())
}
