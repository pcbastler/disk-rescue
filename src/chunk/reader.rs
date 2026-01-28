//! Chunk reading abstraction for accessing recovered data
//!
//! Provides unified access to recovered chunks for concatenation, streaming, and mounting.

use anyhow::{bail, Context, Result};
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use crate::chunk::ChunkMeta;
use crate::chunk::ChunkStatus;
use crate::recovery::RecoveryState;

/// Strategy for handling failed sectors during reads
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FailedSectorStrategy {
    /// Fill with specified byte (default 0x00)
    FillByte(u8),
    /// Fill with 0xDEADBEEF pattern (repeated)
    FillPattern,
    /// Return error on failed sectors
    Error,
}

impl Default for FailedSectorStrategy {
    fn default() -> Self {
        FailedSectorStrategy::FillByte(0x00)
    }
}

/// Information about a single chunk
#[derive(Debug, Clone)]
pub struct ChunkInfo {
    pub chunk_id: u32,
    pub start_sector: u64,
    pub end_sector: u64,
    pub file_path: PathBuf,
    pub status: ChunkStatus,
    pub sectors_failed: Vec<u64>,
}

impl ChunkInfo {
    /// Number of sectors in this chunk
    pub fn sector_count(&self) -> u64 {
        self.end_sector - self.start_sector + 1
    }

    /// Size of this chunk in bytes
    pub fn byte_size(&self, sector_size: u32) -> u64 {
        self.sector_count() * sector_size as u64
    }
}

/// Statistics about chunk reader state
#[derive(Debug, Clone)]
pub struct ChunkReaderStats {
    pub total_chunks: u32,
    pub complete_chunks: u32,
    pub partial_chunks: u32,
    pub failed_chunks: u32,
    pub missing_chunks: u32,
    pub total_sectors: u64,
    pub sectors_ok: u64,
    pub sectors_failed: u64,
    pub sectors_missing: u64,
    pub total_bytes: u64,
}

/// Information about the recovery range
#[derive(Debug, Clone)]
pub struct RecoveryRangeInfo {
    /// First sector of recovery range (device-absolute)
    pub start_sector: u64,
    /// Last sector of recovery range (device-absolute, inclusive)
    pub end_sector: u64,
    /// Total sectors on the source device (if known)
    pub device_total_sectors: Option<u64>,
}

impl RecoveryRangeInfo {
    /// Check if this is a partial disk recovery (not the full device)
    pub fn is_partial(&self) -> bool {
        if self.start_sector > 0 {
            return true;
        }
        if let Some(device_total) = self.device_total_sectors {
            // end_sector is inclusive, so full disk means end_sector == device_total - 1
            if self.end_sector < device_total.saturating_sub(1) {
                return true;
            }
        }
        false
    }

    /// Number of sectors in the recovery range
    pub fn range_sectors(&self) -> u64 {
        self.end_sector - self.start_sector + 1
    }
}

/// Core abstraction for reading recovered chunks
pub struct ChunkReader {
    output_dir: PathBuf,
    chunks_dir: PathBuf,
    meta_dir: PathBuf,
    sector_size: u32,
    total_sectors: u64,
    sectors_per_chunk: u64,
    total_chunks: u32,
    chunks: Vec<Option<ChunkInfo>>,
    failed_strategy: FailedSectorStrategy,
    /// Recovery range information for partial disk detection
    range_info: RecoveryRangeInfo,
}

impl ChunkReader {
    /// Open a chunk reader from a recovery output directory
    pub fn open(output_dir: &Path) -> Result<Self> {
        let state_path = output_dir.join("state.json");
        let state = RecoveryState::load(&state_path)
            .with_context(|| format!("Failed to load state from {:?}", state_path))?;

        Self::open_with_state(output_dir, state)
    }

    /// Open with an already loaded state
    pub fn open_with_state(output_dir: &Path, state: RecoveryState) -> Result<Self> {
        let chunks_dir = output_dir.join("chunks");
        let meta_dir = output_dir.join("meta");

        if !chunks_dir.exists() {
            bail!("Chunks directory not found: {:?}", chunks_dir);
        }

        // Extract device total sectors from stored device info
        let device_total_sectors = state.device_info.as_ref().map(|d| d.total_sectors);

        let range_info = RecoveryRangeInfo {
            start_sector: state.start_sector,
            end_sector: state.end_sector,
            device_total_sectors,
        };

        let mut reader = Self {
            output_dir: output_dir.to_path_buf(),
            chunks_dir,
            meta_dir,
            sector_size: state.sector_size,
            total_sectors: state.total_sectors,
            sectors_per_chunk: state.sectors_per_chunk,
            total_chunks: state.total_chunks,
            chunks: vec![None; state.total_chunks as usize],
            failed_strategy: FailedSectorStrategy::default(),
            range_info,
        };

        reader.discover_chunks()?;

        Ok(reader)
    }

    /// Discover and load chunk information from the output directory
    fn discover_chunks(&mut self) -> Result<()> {
        // First, try to load metadata from meta/ directory
        if self.meta_dir.exists() {
            for entry in fs::read_dir(&self.meta_dir)? {
                let entry = entry?;
                let path = entry.path();
                if path.extension().map_or(false, |e| e == "json") {
                    if let Ok(content) = fs::read_to_string(&path) {
                        if let Ok(meta) = serde_json::from_str::<ChunkMeta>(&content) {
                            let chunk_file = self.chunks_dir.join(meta.filename());
                            if chunk_file.exists() {
                                let chunk_id = meta.chunk_id as usize;
                                if chunk_id < self.chunks.len() {
                                    self.chunks[chunk_id] = Some(ChunkInfo {
                                        chunk_id: meta.chunk_id,
                                        start_sector: meta.start_sector,
                                        end_sector: meta.end_sector,
                                        file_path: chunk_file,
                                        status: meta.status,
                                        sectors_failed: meta.sectors_failed,
                                    });
                                }
                            }
                        }
                    }
                }
            }
        }

        // Also scan chunks directory for .bin files without metadata
        for entry in fs::read_dir(&self.chunks_dir)? {
            let entry = entry?;
            let path = entry.path();
            if path.extension().map_or(false, |e| e == "bin") {
                if let Some(filename) = path.file_name().and_then(|n| n.to_str()) {
                    // Parse filename: NNNNNN_SSSSSSSSSSS-EEEEEEEEEEE.bin
                    if let Some(info) = self.parse_chunk_filename(filename, &path) {
                        let chunk_id = info.chunk_id as usize;
                        if chunk_id < self.chunks.len() && self.chunks[chunk_id].is_none() {
                            self.chunks[chunk_id] = Some(info);
                        }
                    }
                }
            }
        }

        Ok(())
    }

    /// Parse a chunk filename to extract chunk info
    fn parse_chunk_filename(&self, filename: &str, path: &Path) -> Option<ChunkInfo> {
        // Format: NNNNNN_SSSSSSSSSSS-EEEEEEEEEEE.bin
        let name = filename.strip_suffix(".bin")?;
        let parts: Vec<&str> = name.split('_').collect();
        if parts.len() != 2 {
            return None;
        }

        let chunk_id: u32 = parts[0].parse().ok()?;
        let sector_parts: Vec<&str> = parts[1].split('-').collect();
        if sector_parts.len() != 2 {
            return None;
        }

        let start_sector: u64 = sector_parts[0].parse().ok()?;
        let end_sector: u64 = sector_parts[1].parse().ok()?;

        Some(ChunkInfo {
            chunk_id,
            start_sector,
            end_sector,
            file_path: path.to_path_buf(),
            status: ChunkStatus::Complete, // Assume complete if no metadata
            sectors_failed: Vec::new(),
        })
    }

    /// Set the strategy for handling failed sectors
    pub fn set_failed_strategy(&mut self, strategy: FailedSectorStrategy) {
        self.failed_strategy = strategy;
    }

    /// Get the failed sector strategy
    pub fn failed_strategy(&self) -> FailedSectorStrategy {
        self.failed_strategy
    }

    /// Total bytes in the recovered image
    pub fn total_bytes(&self) -> u64 {
        self.total_sectors * self.sector_size as u64
    }

    /// Sector size in bytes
    pub fn sector_size(&self) -> u32 {
        self.sector_size
    }

    /// Total number of sectors
    pub fn total_sectors(&self) -> u64 {
        self.total_sectors
    }

    /// Sectors per chunk
    pub fn sectors_per_chunk(&self) -> u64 {
        self.sectors_per_chunk
    }

    /// Total number of chunks (expected)
    pub fn total_chunks(&self) -> u32 {
        self.total_chunks
    }

    /// Get chunk info by ID
    pub fn chunk(&self, chunk_id: u32) -> Option<&ChunkInfo> {
        self.chunks.get(chunk_id as usize).and_then(|c| c.as_ref())
    }

    /// Iterator over all chunks (including None for missing)
    pub fn chunks(&self) -> impl Iterator<Item = (u32, Option<&ChunkInfo>)> {
        self.chunks
            .iter()
            .enumerate()
            .map(|(id, chunk)| (id as u32, chunk.as_ref()))
    }

    /// Iterator over present chunks only
    pub fn present_chunks(&self) -> impl Iterator<Item = &ChunkInfo> {
        self.chunks.iter().filter_map(|c| c.as_ref())
    }

    /// Calculate expected start sector for a chunk ID
    pub fn chunk_start_sector(&self, chunk_id: u32) -> u64 {
        chunk_id as u64 * self.sectors_per_chunk
    }

    /// Calculate expected end sector for a chunk ID
    pub fn chunk_end_sector(&self, chunk_id: u32) -> u64 {
        let start = self.chunk_start_sector(chunk_id);
        let end = start + self.sectors_per_chunk - 1;
        end.min(self.total_sectors.saturating_sub(1))
    }

    /// Calculate expected byte size for a chunk ID
    pub fn chunk_byte_size(&self, chunk_id: u32) -> u64 {
        let start = self.chunk_start_sector(chunk_id);
        let end = self.chunk_end_sector(chunk_id);
        (end - start + 1) * self.sector_size as u64
    }

    /// Read a complete chunk into memory
    pub fn read_chunk(&self, chunk_id: u32) -> Result<Vec<u8>> {
        let expected_size = self.chunk_byte_size(chunk_id) as usize;
        let mut buffer = vec![0u8; expected_size];

        if let Some(chunk) = self.chunk(chunk_id) {
            // Read the chunk file
            let mut file = File::open(&chunk.file_path)
                .with_context(|| format!("Failed to open chunk file: {:?}", chunk.file_path))?;

            let bytes_read = file.read(&mut buffer)?;

            // Pad if file is smaller than expected
            if bytes_read < expected_size {
                self.fill_buffer(&mut buffer[bytes_read..]);
            }

            // Handle failed sectors
            if !chunk.sectors_failed.is_empty() {
                match self.failed_strategy {
                    FailedSectorStrategy::Error => {
                        bail!(
                            "Chunk {} has {} failed sectors",
                            chunk_id,
                            chunk.sectors_failed.len()
                        );
                    }
                    _ => {
                        // Fill failed sectors with pattern
                        for &sector in &chunk.sectors_failed {
                            let offset_in_chunk = (sector - chunk.start_sector) as usize
                                * self.sector_size as usize;
                            let end = offset_in_chunk + self.sector_size as usize;
                            if end <= buffer.len() {
                                self.fill_buffer(&mut buffer[offset_in_chunk..end]);
                            }
                        }
                    }
                }
            }
        } else {
            // Missing chunk
            match self.failed_strategy {
                FailedSectorStrategy::Error => {
                    bail!("Chunk {} is missing", chunk_id);
                }
                _ => {
                    self.fill_buffer(&mut buffer);
                }
            }
        }

        Ok(buffer)
    }

    /// Fill a buffer according to the failed sector strategy
    fn fill_buffer(&self, buffer: &mut [u8]) {
        match self.failed_strategy {
            FailedSectorStrategy::FillByte(byte) => {
                buffer.fill(byte);
            }
            FailedSectorStrategy::FillPattern => {
                // Fill with 0xDEADBEEF pattern
                let pattern = [0xDE, 0xAD, 0xBE, 0xEF];
                for (i, byte) in buffer.iter_mut().enumerate() {
                    *byte = pattern[i % 4];
                }
            }
            FailedSectorStrategy::Error => {
                // Should not reach here, but fill with zeros just in case
                buffer.fill(0);
            }
        }
    }

    /// Random access read at byte offset
    pub fn read_at(&self, buf: &mut [u8], offset: u64) -> Result<usize> {
        if offset >= self.total_bytes() {
            return Ok(0);
        }

        let bytes_to_read = buf.len().min((self.total_bytes() - offset) as usize);
        let mut bytes_read = 0;

        while bytes_read < bytes_to_read {
            let current_offset = offset + bytes_read as u64;
            let current_sector = current_offset / self.sector_size as u64;
            let chunk_id = (current_sector / self.sectors_per_chunk) as u32;

            if chunk_id >= self.total_chunks {
                break;
            }

            // Calculate position within the chunk
            let chunk_start_sector = self.chunk_start_sector(chunk_id);
            let chunk_byte_offset = chunk_start_sector * self.sector_size as u64;
            let offset_in_chunk = current_offset - chunk_byte_offset;

            // Calculate how many bytes we can read from this chunk
            let chunk_size = self.chunk_byte_size(chunk_id);
            let remaining_in_chunk = (chunk_size - offset_in_chunk) as usize;
            let remaining_to_read = bytes_to_read - bytes_read;
            let to_read_from_chunk = remaining_in_chunk.min(remaining_to_read);

            // Read the chunk data
            let chunk_data = self.read_chunk(chunk_id)?;
            let src_start = offset_in_chunk as usize;
            let src_end = src_start + to_read_from_chunk;

            if src_end <= chunk_data.len() {
                buf[bytes_read..bytes_read + to_read_from_chunk]
                    .copy_from_slice(&chunk_data[src_start..src_end]);
            } else {
                // Chunk data is shorter than expected, fill the rest
                let available = chunk_data.len().saturating_sub(src_start);
                if available > 0 {
                    buf[bytes_read..bytes_read + available]
                        .copy_from_slice(&chunk_data[src_start..]);
                }
                self.fill_buffer(&mut buf[bytes_read + available..bytes_read + to_read_from_chunk]);
            }

            bytes_read += to_read_from_chunk;
        }

        Ok(bytes_read)
    }

    /// Stream all chunks sequentially to a writer
    pub fn stream_to<W: Write>(&self, writer: &mut W) -> Result<u64> {
        let mut total_written = 0u64;

        for chunk_id in 0..self.total_chunks {
            let data = self.read_chunk(chunk_id)?;
            writer.write_all(&data)?;
            total_written += data.len() as u64;
        }

        Ok(total_written)
    }

    /// Stream all chunks with a progress callback
    pub fn stream_to_with_progress<W, F>(
        &self,
        writer: &mut W,
        mut progress: F,
    ) -> Result<u64>
    where
        W: Write,
        F: FnMut(u32, u64),
    {
        let mut total_written = 0u64;

        for chunk_id in 0..self.total_chunks {
            let data = self.read_chunk(chunk_id)?;
            writer.write_all(&data)?;
            total_written += data.len() as u64;
            progress(chunk_id, total_written);
        }

        Ok(total_written)
    }

    /// Get statistics about the chunks
    pub fn statistics(&self) -> ChunkReaderStats {
        let mut stats = ChunkReaderStats {
            total_chunks: self.total_chunks,
            complete_chunks: 0,
            partial_chunks: 0,
            failed_chunks: 0,
            missing_chunks: 0,
            total_sectors: self.total_sectors,
            sectors_ok: 0,
            sectors_failed: 0,
            sectors_missing: 0,
            total_bytes: self.total_bytes(),
        };

        for chunk_id in 0..self.total_chunks {
            let chunk_sectors = self.chunk_end_sector(chunk_id) - self.chunk_start_sector(chunk_id) + 1;

            match self.chunk(chunk_id) {
                Some(chunk) => {
                    let failed_count = chunk.sectors_failed.len() as u64;
                    let ok_count = chunk_sectors.saturating_sub(failed_count);

                    stats.sectors_ok += ok_count;
                    stats.sectors_failed += failed_count;

                    match chunk.status {
                        ChunkStatus::Complete => stats.complete_chunks += 1,
                        ChunkStatus::Partial => stats.partial_chunks += 1,
                        ChunkStatus::Failed => stats.failed_chunks += 1,
                        _ => {}
                    }
                }
                None => {
                    stats.missing_chunks += 1;
                    stats.sectors_missing += chunk_sectors;
                }
            }
        }

        stats
    }

    /// Output directory path
    pub fn output_dir(&self) -> &Path {
        &self.output_dir
    }

    /// Chunks directory path
    pub fn chunks_dir(&self) -> &Path {
        &self.chunks_dir
    }

    /// Get recovery range information
    pub fn range_info(&self) -> &RecoveryRangeInfo {
        &self.range_info
    }

    /// Check if this is a partial disk recovery
    pub fn is_partial_recovery(&self) -> bool {
        self.range_info.is_partial()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_reader() -> ChunkReader {
        ChunkReader {
            output_dir: PathBuf::new(),
            chunks_dir: PathBuf::new(),
            meta_dir: PathBuf::new(),
            sector_size: 512,
            total_sectors: 1000,
            sectors_per_chunk: 100,
            total_chunks: 10,
            chunks: vec![],
            failed_strategy: FailedSectorStrategy::FillByte(0x00),
            range_info: RecoveryRangeInfo {
                start_sector: 0,
                end_sector: 999,
                device_total_sectors: Some(1000),
            },
        }
    }

    #[test]
    fn test_fill_pattern() {
        let mut reader = test_reader();
        reader.failed_strategy = FailedSectorStrategy::FillPattern;

        let mut buf = vec![0u8; 8];
        reader.fill_buffer(&mut buf);
        assert_eq!(buf, vec![0xDE, 0xAD, 0xBE, 0xEF, 0xDE, 0xAD, 0xBE, 0xEF]);
    }

    #[test]
    fn test_fill_byte() {
        let mut reader = test_reader();
        reader.failed_strategy = FailedSectorStrategy::FillByte(0xAA);

        let mut buf = vec![0u8; 4];
        reader.fill_buffer(&mut buf);
        assert_eq!(buf, vec![0xAA, 0xAA, 0xAA, 0xAA]);
    }

    #[test]
    fn test_partial_recovery_detection() {
        // Full disk recovery
        let info = RecoveryRangeInfo {
            start_sector: 0,
            end_sector: 999,
            device_total_sectors: Some(1000),
        };
        assert!(!info.is_partial());

        // Partial: starts at non-zero
        let info = RecoveryRangeInfo {
            start_sector: 100,
            end_sector: 999,
            device_total_sectors: Some(1000),
        };
        assert!(info.is_partial());

        // Partial: ends before device end
        let info = RecoveryRangeInfo {
            start_sector: 0,
            end_sector: 500,
            device_total_sectors: Some(1000),
        };
        assert!(info.is_partial());

        // Unknown device size: assume not partial if start is 0
        let info = RecoveryRangeInfo {
            start_sector: 0,
            end_sector: 999,
            device_total_sectors: None,
        };
        assert!(!info.is_partial());

        // Unknown device size: partial if start > 0
        let info = RecoveryRangeInfo {
            start_sector: 100,
            end_sector: 999,
            device_total_sectors: None,
        };
        assert!(info.is_partial());
    }
}
