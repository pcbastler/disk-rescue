//! Chunk file writing

use anyhow::Result;
use std::path::Path;

/// Write chunk data to file
pub fn write_chunk(path: &Path, data: &[u8]) -> Result<()> {
    std::fs::write(path, data)?;
    Ok(())
}

/// Write chunk data with sync
pub fn write_chunk_sync(path: &Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    let mut file = std::fs::File::create(path)?;
    file.write_all(data)?;
    file.sync_all()?;
    Ok(())
}
