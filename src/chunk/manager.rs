//! Chunk lifecycle management

use anyhow::Result;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{ChunkMeta, ChunkStatus};

/// Manages chunk lifecycle and persistence
pub struct ChunkManager {
    output_dir: PathBuf,
    chunks_dir: PathBuf,
    meta_dir: PathBuf,
    chunks: HashMap<u32, ChunkMeta>,
    total_chunks: u32,
}

impl ChunkManager {
    /// Create a new chunk manager
    pub fn new(output_dir: &Path, total_sectors: u64, sectors_per_chunk: u64) -> Self {
        let total_chunks = ((total_sectors + sectors_per_chunk - 1) / sectors_per_chunk) as u32;

        Self {
            output_dir: output_dir.to_path_buf(),
            chunks_dir: output_dir.join("chunks"),
            meta_dir: output_dir.join("meta"),
            chunks: HashMap::new(),
            total_chunks,
        }
    }

    /// Initialize directory structure
    pub fn init(&self) -> Result<()> {
        std::fs::create_dir_all(&self.chunks_dir)?;
        std::fs::create_dir_all(&self.meta_dir)?;
        std::fs::create_dir_all(self.output_dir.join("variants"))?;
        std::fs::create_dir_all(self.output_dir.join("logs"))?;
        std::fs::create_dir_all(self.output_dir.join("reports"))?;
        Ok(())
    }

    /// Get chunks with specific status
    pub fn get_chunks_by_status(&self, status: ChunkStatus) -> Vec<u32> {
        self.chunks
            .iter()
            .filter(|(_, meta)| meta.status == status)
            .map(|(id, _)| *id)
            .collect()
    }

    /// Get chunk metadata
    pub fn get_chunk(&self, id: u32) -> Option<&ChunkMeta> {
        self.chunks.get(&id)
    }

    /// Update chunk metadata
    pub fn update_chunk(&mut self, meta: ChunkMeta) -> Result<()> {
        let id = meta.chunk_id;
        self.chunks.insert(id, meta);
        // TODO: Persist to disk
        Ok(())
    }

    /// Total number of chunks
    pub fn total_chunks(&self) -> u32 {
        self.total_chunks
    }
}
