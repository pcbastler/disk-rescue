//! Chunk verification
//!
//! Verifies integrity of recovered chunks.

use anyhow::{Context, Result};
use indicatif::{ProgressBar, ProgressStyle};
use sha2::{Sha256, Digest};
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;
use tracing::{debug, info, warn};

use crate::chunk::{ChunkMeta, chunk_relative_path};
use crate::recovery::RecoveryState;

/// Result of verifying a single chunk
#[derive(Debug, Clone)]
pub struct ChunkVerifyResult {
    pub chunk_id: u32,
    pub exists: bool,
    pub size_ok: bool,
    pub expected_size: u64,
    pub actual_size: Option<u64>,
    pub checksum: Option<[u8; 32]>,
    pub checksum_match: Option<bool>,
}

/// Summary of verification
#[derive(Debug)]
pub struct VerifyResult {
    pub total_chunks: u32,
    pub chunks_verified: u32,
    pub chunks_missing: u32,
    pub chunks_size_mismatch: u32,
    pub chunks_checksum_mismatch: u32,
    pub chunks_ok: u32,
    pub checksums_computed: u32,
    pub checksums_updated: u32,
}

/// Options for verification
pub struct VerifyOptions {
    /// Specific chunk to verify (None = all)
    pub chunk: Option<u32>,
    /// Update checksums in metadata if missing
    pub update_checksums: bool,
    /// Show progress
    pub show_progress: bool,
}

impl Default for VerifyOptions {
    fn default() -> Self {
        Self {
            chunk: None,
            update_checksums: false,
            show_progress: true,
        }
    }
}

/// Verify chunks in a recovery session
pub fn verify_chunks(output_dir: &Path, options: VerifyOptions) -> Result<VerifyResult> {
    let state_path = output_dir.join("state.json");
    let state = RecoveryState::load(&state_path)
        .context("Failed to load recovery state")?;

    let chunks_dir = output_dir.join("chunks");
    let meta_dir = output_dir.join("meta");

    // Determine which chunks to verify
    let chunks_to_verify: Vec<u32> = if let Some(chunk_id) = options.chunk {
        vec![chunk_id]
    } else {
        (0..state.total_chunks).collect()
    };

    info!("Verifying {} chunks", chunks_to_verify.len());

    // Set up progress bar
    let progress = if options.show_progress {
        let pb = ProgressBar::new(chunks_to_verify.len() as u64);
        pb.set_style(
            ProgressStyle::default_bar()
                .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} ({eta})")
                .unwrap()
                .progress_chars("#>-"),
        );
        Some(pb)
    } else {
        None
    };

    let mut result = VerifyResult {
        total_chunks: chunks_to_verify.len() as u32,
        chunks_verified: 0,
        chunks_missing: 0,
        chunks_size_mismatch: 0,
        chunks_checksum_mismatch: 0,
        chunks_ok: 0,
        checksums_computed: 0,
        checksums_updated: 0,
    };

    for chunk_id in chunks_to_verify {
        let chunk_result = verify_single_chunk(
            chunk_id,
            &state,
            &chunks_dir,
            &meta_dir,
            options.update_checksums,
        )?;

        result.chunks_verified += 1;

        if !chunk_result.exists {
            result.chunks_missing += 1;
        } else if !chunk_result.size_ok {
            result.chunks_size_mismatch += 1;
        } else if chunk_result.checksum_match == Some(false) {
            result.chunks_checksum_mismatch += 1;
        } else {
            result.chunks_ok += 1;
        }

        if chunk_result.checksum.is_some() {
            result.checksums_computed += 1;
        }

        if let Some(pb) = &progress {
            pb.inc(1);
        }
    }

    if let Some(pb) = progress {
        pb.finish_with_message("Verification complete");
    }

    Ok(result)
}

/// Verify a single chunk
fn verify_single_chunk(
    chunk_id: u32,
    state: &RecoveryState,
    chunks_dir: &Path,
    meta_dir: &Path,
    update_checksum: bool,
) -> Result<ChunkVerifyResult> {
    // Calculate expected values
    let start_sector = chunk_id as u64 * state.sectors_per_chunk;
    let end_sector = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
        .min(state.total_sectors.saturating_sub(1));
    let expected_size = (end_sector - start_sector + 1) * state.sector_size as u64;

    // Get chunks_per_directory from config
    let chunks_per_directory = state
        .config_snapshot
        .as_ref()
        .map(|c| c.output.chunks_per_directory)
        .unwrap_or(0);

    // Find chunk file (check both subdirectory and flat structure)
    let chunk_path = find_chunk_file(
        chunks_dir,
        chunk_id,
        start_sector,
        end_sector,
        chunks_per_directory,
    );

    // Load metadata
    let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
    let mut meta: Option<ChunkMeta> = if meta_path.exists() {
        let content = fs::read_to_string(&meta_path)?;
        Some(serde_json::from_str(&content)?)
    } else {
        None
    };

    // Check if file exists
    let chunk_path = match chunk_path {
        Some(path) if path.exists() => path,
        _ => {
            debug!("Chunk {} missing", chunk_id);
            return Ok(ChunkVerifyResult {
                chunk_id,
                exists: false,
                size_ok: false,
                expected_size,
                actual_size: None,
                checksum: None,
                checksum_match: None,
            });
        }
    };

    // Check file size
    let file_meta = fs::metadata(&chunk_path)?;
    let actual_size = file_meta.len();
    let size_ok = actual_size == expected_size;

    if !size_ok {
        warn!(
            "Chunk {} size mismatch: expected {}, got {}",
            chunk_id, expected_size, actual_size
        );
    }

    // Compute checksum
    let checksum = compute_sha256(&chunk_path)?;

    // Compare with stored checksum
    let checksum_match = if let Some(ref m) = meta {
        if let Some(stored) = m.checksum {
            Some(stored == checksum)
        } else {
            None
        }
    } else {
        None
    };

    if checksum_match == Some(false) {
        warn!("Chunk {} checksum mismatch!", chunk_id);
    }

    // Update checksum in metadata if requested
    if update_checksum {
        if let Some(ref mut m) = meta {
            if m.checksum.is_none() || checksum_match == Some(false) {
                m.checksum = Some(checksum);
                m.updated_at = chrono::Utc::now();
                let content = serde_json::to_string_pretty(m)?;
                fs::write(&meta_path, content)?;
                debug!("Updated checksum for chunk {}", chunk_id);
            }
        }
    }

    Ok(ChunkVerifyResult {
        chunk_id,
        exists: true,
        size_ok,
        expected_size,
        actual_size: Some(actual_size),
        checksum: Some(checksum),
        checksum_match,
    })
}

/// Find chunk file, checking both subdirectory structure and flat structure
fn find_chunk_file(
    chunks_dir: &Path,
    chunk_id: u32,
    start_sector: u64,
    end_sector: u64,
    chunks_per_directory: u32,
) -> Option<std::path::PathBuf> {
    // Check subdirectory path first (if configured)
    if chunks_per_directory > 0 {
        let relative = chunk_relative_path(chunk_id, start_sector, end_sector, chunks_per_directory);
        let subdir_path = chunks_dir.join(&relative);
        if subdir_path.exists() {
            return Some(subdir_path);
        }
    }

    // Fall back to flat structure
    let flat_filename = format!(
        "{:06}_{:011}-{:011}.bin",
        chunk_id, start_sector, end_sector
    );
    let flat_path = chunks_dir.join(&flat_filename);
    if flat_path.exists() {
        return Some(flat_path);
    }

    None
}

/// Compute SHA256 of a file
fn compute_sha256(path: &Path) -> Result<[u8; 32]> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024]; // 1MB buffer

    loop {
        let bytes_read = file.read(&mut buffer)?;
        if bytes_read == 0 {
            break;
        }
        hasher.update(&buffer[..bytes_read]);
    }

    let result = hasher.finalize();
    let mut checksum = [0u8; 32];
    checksum.copy_from_slice(&result);
    Ok(checksum)
}

/// Print verification summary
pub fn print_verify_summary(result: &VerifyResult) {
    println!();
    println!("Verification Summary");
    println!("====================");
    println!("Total chunks:      {}", result.total_chunks);
    println!("Verified:          {}", result.chunks_verified);
    println!();
    println!("Results:");
    println!("  OK:              {:>6}  ✓", result.chunks_ok);
    println!("  Missing:         {:>6}  ✗", result.chunks_missing);
    println!("  Size mismatch:   {:>6}  ⚠", result.chunks_size_mismatch);
    println!("  Checksum error:  {:>6}  ✗", result.chunks_checksum_mismatch);
    println!();

    if result.chunks_missing == 0
        && result.chunks_size_mismatch == 0
        && result.chunks_checksum_mismatch == 0
    {
        println!("All chunks verified successfully!");
    } else {
        println!("WARNING: Some chunks have issues!");
    }
}

/// Format checksum as hex string
pub fn checksum_to_hex(checksum: &[u8; 32]) -> String {
    checksum.iter().map(|b| format!("{:02x}", b)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_checksum_to_hex() {
        let checksum = [0u8; 32];
        let hex = checksum_to_hex(&checksum);
        assert_eq!(hex.len(), 64);
        assert!(hex.chars().all(|c| c == '0'));
    }
}
