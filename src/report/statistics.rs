//! Recovery statistics calculation

use crate::chunk::{ChunkMeta, ChunkStatus};

/// Calculate aggregate statistics from chunks
pub fn calculate_statistics(chunks: &[ChunkMeta]) -> AggregateStats {
    let mut stats = AggregateStats::default();

    for chunk in chunks {
        match chunk.status {
            ChunkStatus::Complete => stats.chunks_complete += 1,
            ChunkStatus::Partial => stats.chunks_partial += 1,
            ChunkStatus::Failed => stats.chunks_failed += 1,
            ChunkStatus::Pending => stats.chunks_pending += 1,
            ChunkStatus::InProgress => {}
        }

        stats.sectors_ok += chunk.sectors_ok;
        stats.sectors_failed += chunk.sectors_failed.len() as u64;
        stats.power_cycles += chunk.power_cycles as u32;
    }

    stats
}

/// Aggregate statistics
#[derive(Debug, Default)]
pub struct AggregateStats {
    pub chunks_complete: u32,
    pub chunks_partial: u32,
    pub chunks_failed: u32,
    pub chunks_pending: u32,
    pub sectors_ok: u64,
    pub sectors_failed: u64,
    pub power_cycles: u32,
}
