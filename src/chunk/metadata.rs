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
}
