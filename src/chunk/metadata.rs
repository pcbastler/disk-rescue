//! Chunk metadata structures

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Chunk status enumeration
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChunkStatus {
    /// Not yet attempted
    Pending,
    /// Currently being processed
    InProgress,
    /// All sectors read successfully
    Complete,
    /// Some sectors failed, some succeeded
    Partial,
    /// All attempts exhausted, some sectors unrecoverable
    Failed,
}

impl Default for ChunkStatus {
    fn default() -> Self {
        ChunkStatus::Pending
    }
}

/// Metadata for a single chunk
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkMeta {
    /// Unique chunk identifier (sequential)
    pub chunk_id: u32,
    /// First sector in this chunk (inclusive)
    pub start_sector: u64,
    /// Last sector in this chunk (inclusive)
    pub end_sector: u64,
    /// Current status
    pub status: ChunkStatus,
    /// Total read attempts across all passes
    pub total_attempts: u16,
    /// Successfully read sectors
    pub sectors_ok: u64,
    /// List of sectors that failed to read
    pub sectors_failed: Vec<u64>,
    /// List of sectors with low confidence
    pub sectors_uncertain: Vec<UncertainSector>,
    /// SHA256 checksum of chunk data (if complete)
    pub checksum: Option<[u8; 32]>,
    /// Timestamps
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    /// Timing statistics
    pub read_times_ms: Vec<u64>,
    pub power_cycles: u16,
    /// Which pass completed this chunk
    pub completed_in_pass: Option<u8>,
}

/// Information about an uncertain sector
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UncertainSector {
    pub sector: u64,
    pub confidence: f32,
    pub variants_saved: u8,
    pub chosen_variant: Option<u8>,
}

impl ChunkMeta {
    /// Create new chunk metadata
    pub fn new(chunk_id: u32, start_sector: u64, end_sector: u64) -> Self {
        let now = Utc::now();
        Self {
            chunk_id,
            start_sector,
            end_sector,
            status: ChunkStatus::Pending,
            total_attempts: 0,
            sectors_ok: 0,
            sectors_failed: Vec::new(),
            sectors_uncertain: Vec::new(),
            checksum: None,
            created_at: now,
            updated_at: now,
            completed_at: None,
            read_times_ms: Vec::new(),
            power_cycles: 0,
            completed_in_pass: None,
        }
    }

    /// Number of sectors in this chunk
    pub fn sector_count(&self) -> u64 {
        self.end_sector - self.start_sector + 1
    }

    /// Generate chunk filename
    pub fn filename(&self) -> String {
        format!(
            "{:06}_{:011}-{:011}.bin",
            self.chunk_id, self.start_sector, self.end_sector
        )
    }

    /// Generate relative path including subdirectory (if chunks_per_directory > 0)
    pub fn relative_path(&self, chunks_per_directory: u32) -> std::path::PathBuf {
        let filename = self.filename();
        if chunks_per_directory == 0 {
            std::path::PathBuf::from(filename)
        } else {
            let subdir = chunk_subdirectory(self.chunk_id, chunks_per_directory);
            std::path::PathBuf::from(subdir).join(filename)
        }
    }
}

/// Calculate subdirectory name for a chunk ID
///
/// Returns subdirectory name like "000000-000999" for chunks 0-999 when chunks_per_directory=1000
pub fn chunk_subdirectory(chunk_id: u32, chunks_per_directory: u32) -> String {
    if chunks_per_directory == 0 {
        return String::new();
    }
    let dir_index = chunk_id / chunks_per_directory;
    let start = dir_index * chunks_per_directory;
    let end = start + chunks_per_directory - 1;
    format!("{:06}-{:06}", start, end)
}

/// Generate chunk filename from parameters (without ChunkMeta)
pub fn chunk_filename(chunk_id: u32, start_sector: u64, end_sector: u64) -> String {
    format!(
        "{:06}_{:011}-{:011}.bin",
        chunk_id, start_sector, end_sector
    )
}

/// Generate full relative path for a chunk (including subdirectory if applicable)
pub fn chunk_relative_path(
    chunk_id: u32,
    start_sector: u64,
    end_sector: u64,
    chunks_per_directory: u32,
) -> std::path::PathBuf {
    let filename = chunk_filename(chunk_id, start_sector, end_sector);
    if chunks_per_directory == 0 {
        std::path::PathBuf::from(filename)
    } else {
        let subdir = chunk_subdirectory(chunk_id, chunks_per_directory);
        std::path::PathBuf::from(subdir).join(filename)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_chunk_subdirectory_disabled() {
        assert_eq!(chunk_subdirectory(0, 0), "");
        assert_eq!(chunk_subdirectory(1000, 0), "");
        assert_eq!(chunk_subdirectory(999999, 0), "");
    }

    #[test]
    fn test_chunk_subdirectory_1000() {
        // First directory: 0-999
        assert_eq!(chunk_subdirectory(0, 1000), "000000-000999");
        assert_eq!(chunk_subdirectory(500, 1000), "000000-000999");
        assert_eq!(chunk_subdirectory(999, 1000), "000000-000999");

        // Second directory: 1000-1999
        assert_eq!(chunk_subdirectory(1000, 1000), "001000-001999");
        assert_eq!(chunk_subdirectory(1500, 1000), "001000-001999");
        assert_eq!(chunk_subdirectory(1999, 1000), "001000-001999");

        // Third directory: 2000-2999
        assert_eq!(chunk_subdirectory(2000, 1000), "002000-002999");
    }

    #[test]
    fn test_chunk_subdirectory_100() {
        assert_eq!(chunk_subdirectory(0, 100), "000000-000099");
        assert_eq!(chunk_subdirectory(99, 100), "000000-000099");
        assert_eq!(chunk_subdirectory(100, 100), "000100-000199");
        assert_eq!(chunk_subdirectory(150, 100), "000100-000199");
    }

    #[test]
    fn test_chunk_relative_path_disabled() {
        let path = chunk_relative_path(42, 1000, 1999, 0);
        assert_eq!(path.to_str().unwrap(), "000042_00000001000-00000001999.bin");
    }

    #[test]
    fn test_chunk_relative_path_with_subdirectory() {
        let path = chunk_relative_path(42, 1000, 1999, 1000);
        assert_eq!(
            path.to_str().unwrap(),
            "000000-000999/000042_00000001000-00000001999.bin"
        );

        let path = chunk_relative_path(1500, 300000, 300999, 1000);
        assert_eq!(
            path.to_str().unwrap(),
            "001000-001999/001500_00000300000-00000300999.bin"
        );
    }

    #[test]
    fn test_chunk_filename() {
        assert_eq!(
            chunk_filename(0, 0, 999),
            "000000_00000000000-00000000999.bin"
        );
        assert_eq!(
            chunk_filename(42, 42000, 42999),
            "000042_00000042000-00000042999.bin"
        );
        assert_eq!(
            chunk_filename(999999, 99999900000, 99999999999),
            "999999_99999900000-99999999999.bin"
        );
    }
}
