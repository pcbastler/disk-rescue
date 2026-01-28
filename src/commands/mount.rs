//! Mount command - mount chunks as a FUSE filesystem

use anyhow::Result;
use std::path::PathBuf;
use tracing::info;

use crate::cli::{load_session, get_fill_byte};
use crate::chunk::{self, MountOptions};

pub fn run(
    directory: Option<PathBuf>,
    mountpoint: PathBuf,
    fill_byte: Option<String>,
    fill_pattern: bool,
    filename: String,
    foreground: bool,
    cache_size_mb: usize,
) -> Result<()> {
    let session = load_session(directory)?;

    info!("Mounting FUSE filesystem for {:?}", session.output_dir);

    let fill_byte = get_fill_byte(fill_byte.as_deref(), Some(&session))?;

    let options = MountOptions {
        fill_byte,
        fill_pattern,
        filename,
        foreground,
        cache_size_mb,
    };

    chunk::mount(&session.output_dir, &mountpoint, options)?;

    Ok(())
}
