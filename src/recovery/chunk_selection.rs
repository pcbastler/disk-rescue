//! Chunk selection logic
//!
//! Functions for selecting which chunks to process during recovery.
//! Consolidates the various filtering and selection operations.

use anyhow::{bail, Result};
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{info, warn};

use crate::chunk::{ChunkMeta, ChunkStatus, chunk_relative_path};
use crate::config::PassConfig;
use crate::recovery::{RecoveryState, ChunkSelector};

/// Options for selecting chunks
pub struct SelectionOptions {
    /// Specific chunk to process (overrides range)
    pub specific_chunk: Option<u32>,
    /// Start from this chunk
    pub from_chunk: Option<u32>,
    /// End at this chunk
    pub to_chunk: Option<u32>,
    /// Process in reverse order
    pub reverse: bool,
    /// Skip already complete chunks
    pub skip_complete: bool,
}

impl SelectionOptions {
    /// Create selection options from RunOptions values
    pub fn new(
        specific_chunk: Option<u32>,
        from_chunk: Option<u32>,
        to_chunk: Option<u32>,
        reverse: bool,
        skip_complete: bool,
    ) -> Self {
        Self {
            specific_chunk,
            from_chunk,
            to_chunk,
            reverse,
            skip_complete,
        }
    }
}

/// Select chunks to process for a recovery pass
///
/// Combines pass configuration with explicit options to determine which chunks to process.
pub fn select_chunks_for_pass(
    state: &RecoveryState,
    options: &SelectionOptions,
    pass_config: &PassConfig,
    meta_dir: &Path,
    chunks_dir: &Path,
) -> Result<Vec<u32>> {
    // Handle specific chunk request
    if let Some(chunk_id) = options.specific_chunk {
        if chunk_id >= state.total_chunks {
            bail!("Chunk {} does not exist (max: {})", chunk_id, state.total_chunks - 1);
        }
        return Ok(vec![chunk_id]);
    }

    // Create selector from pass config
    let mut selector = ChunkSelector::from_config(pass_config);

    // Override with explicit options if provided
    if options.from_chunk.is_some() || options.to_chunk.is_some() {
        selector.from_chunk = options.from_chunk;
        selector.to_chunk = options.to_chunk;
    }
    if options.reverse {
        selector.reverse = true;
    }

    // Get initial chunk list from selector
    let mut chunks = selector.select_chunks(state.total_chunks, meta_dir)?;

    // Additional filtering based on skip_complete option
    if options.skip_complete {
        let chunks_per_directory = state
            .config_snapshot
            .as_ref()
            .map(|c| c.output.chunks_per_directory)
            .unwrap_or(0);

        let original_count = chunks.len();
        chunks = filter_incomplete_chunks(
            chunks,
            state,
            meta_dir,
            chunks_dir,
            chunks_per_directory,
        );

        let skipped = original_count - chunks.len();
        if skipped > 0 {
            info!("Skipping {} already complete chunks", skipped);
        }
    }

    Ok(chunks)
}

/// Select chunks using basic range options (no pass config)
///
/// Used when no specific pass is configured.
pub fn select_chunks_simple(
    state: &RecoveryState,
    options: &SelectionOptions,
    meta_dir: &Path,
    chunks_dir: &Path,
) -> Result<Vec<u32>> {
    // Handle specific chunk request
    if let Some(chunk_id) = options.specific_chunk {
        if chunk_id >= state.total_chunks {
            bail!("Chunk {} does not exist (max: {})", chunk_id, state.total_chunks - 1);
        }
        return Ok(vec![chunk_id]);
    }

    // Get chunk range
    let mut chunks = get_chunk_range(state.total_chunks, options.from_chunk, options.to_chunk)?;

    // Filter out complete chunks if requested
    if options.skip_complete {
        let chunks_per_directory = state
            .config_snapshot
            .as_ref()
            .map(|c| c.output.chunks_per_directory)
            .unwrap_or(0);

        let original_count = chunks.len();
        chunks = filter_incomplete_chunks(
            chunks,
            state,
            meta_dir,
            chunks_dir,
            chunks_per_directory,
        );

        let skipped = original_count - chunks.len();
        if skipped > 0 {
            info!("Skipping {} already complete chunks", skipped);
        }
    }

    // Reverse if requested
    if options.reverse {
        chunks.reverse();
    }

    Ok(chunks)
}

/// Get the base chunk range from options
fn get_chunk_range(
    total_chunks: u32,
    from_chunk: Option<u32>,
    to_chunk: Option<u32>,
) -> Result<Vec<u32>> {
    let from = from_chunk.unwrap_or(0);
    let to = to_chunk.unwrap_or(total_chunks.saturating_sub(1));

    if from >= total_chunks || to >= total_chunks {
        bail!(
            "Chunk range {}-{} is invalid (max: {})",
            from,
            to,
            total_chunks.saturating_sub(1)
        );
    }

    Ok((from..=to).collect())
}

/// Filter out chunks that are already complete
fn filter_incomplete_chunks(
    chunks: Vec<u32>,
    state: &RecoveryState,
    meta_dir: &Path,
    chunks_dir: &Path,
    chunks_per_directory: u32,
) -> Vec<u32> {
    chunks.into_iter()
        .filter(|&chunk_id| {
            !is_chunk_complete(
                chunk_id,
                state,
                meta_dir,
                chunks_dir,
                chunks_per_directory,
            )
        })
        .collect()
}

/// Check if a chunk is complete (both metadata status and file size)
fn is_chunk_complete(
    chunk_id: u32,
    state: &RecoveryState,
    meta_dir: &Path,
    chunks_dir: &Path,
    chunks_per_directory: u32,
) -> bool {
    let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));

    let meta = match fs::read_to_string(&meta_path) {
        Ok(content) => match serde_json::from_str::<ChunkMeta>(&content) {
            Ok(m) => m,
            Err(_) => return false,
        },
        Err(_) => return false,
    };

    // Must be marked complete
    if meta.status != ChunkStatus::Complete {
        return false;
    }

    // Verify actual file size matches expected
    let expected_sectors = meta.end_sector - meta.start_sector + 1;
    let expected_bytes = expected_sectors * state.sector_size as u64;

    let chunk_path = find_chunk_path(
        chunks_dir,
        chunk_id,
        meta.start_sector,
        meta.end_sector,
        chunks_per_directory,
    );

    match chunk_path {
        Some(path) => {
            match fs::metadata(&path) {
                Ok(file_meta) => {
                    if file_meta.len() == expected_bytes {
                        true
                    } else {
                        warn!(
                            "Chunk {} marked complete but file size mismatch ({} vs {} expected)",
                            chunk_id, file_meta.len(), expected_bytes
                        );
                        false
                    }
                }
                Err(_) => false,
            }
        }
        None => false,
    }
}

/// Find chunk file path, checking both subdirectory and flat structure
///
/// Returns the first existing path, preferring subdirectory if chunks_per_directory > 0.
pub fn find_chunk_path(
    chunks_dir: &Path,
    chunk_id: u32,
    start_sector: u64,
    end_sector: u64,
    chunks_per_directory: u32,
) -> Option<PathBuf> {
    // Calculate both possible paths
    let relative = chunk_relative_path(chunk_id, start_sector, end_sector, chunks_per_directory);
    let subdir_path = chunks_dir.join(&relative);

    // If using subdirectories, check that path first
    if chunks_per_directory > 0 && subdir_path.exists() {
        return Some(subdir_path);
    }

    // Fall back to flat structure (for backward compatibility)
    let flat_filename = format!(
        "{:06}_{:011}-{:011}.bin",
        chunk_id, start_sector, end_sector
    );
    let flat_path = chunks_dir.join(&flat_filename);
    if flat_path.exists() {
        return Some(flat_path);
    }

    // If chunks_per_directory > 0 but file doesn't exist yet, return the subdirectory path
    // (this is where new files should be written)
    if chunks_per_directory > 0 {
        return Some(subdir_path);
    }

    // Return flat path as default for new files when chunks_per_directory = 0
    Some(flat_path)
}

/// Calculate the sector range for a chunk
pub fn calculate_sector_range(
    chunk_id: u32,
    state: &RecoveryState,
) -> (u64, u64) {
    let chunk_offset = chunk_id as u64 * state.sectors_per_chunk;
    let chunk_end_offset = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
        .min(state.total_sectors.saturating_sub(1));
    let start_sector = state.start_sector + chunk_offset;
    let end_sector = state.start_sector + chunk_end_offset;
    (start_sector, end_sector)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_chunk_range_full() {
        let chunks = get_chunk_range(10, None, None).unwrap();
        assert_eq!(chunks, vec![0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    }

    #[test]
    fn test_get_chunk_range_partial() {
        let chunks = get_chunk_range(10, Some(2), Some(5)).unwrap();
        assert_eq!(chunks, vec![2, 3, 4, 5]);
    }

    #[test]
    fn test_get_chunk_range_invalid() {
        let result = get_chunk_range(10, Some(5), Some(15));
        assert!(result.is_err());
    }

    #[test]
    fn test_selection_options_new() {
        let opts = SelectionOptions::new(Some(5), None, None, false, true);
        assert_eq!(opts.specific_chunk, Some(5));
        assert!(opts.skip_complete);
        assert!(!opts.reverse);
    }
}
