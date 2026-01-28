//! Multi-Pass Recovery Logic
//!
//! Implements configurable recovery passes with additive-only updates.
//! Re-running never deletes previous findings, only adds new data.

use anyhow::{Context, Result};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tracing::{debug, info, warn};

use crate::chunk::{ChunkMeta, ChunkStatus};
use crate::config::{PassConfig, ReadDirection};

/// Default pass configurations
pub fn default_passes() -> Vec<PassConfig> {
    vec![
        PassConfig {
            name: "Quick Scan".to_string(),
            batch_sectors: 10000,
            max_retries: 0,
            power_cycle_on_error: false,
            skip_completed: true,
            target_status: None,
            consistency_check: false,
            direction: ReadDirection::Forward,
        },
        PassConfig {
            name: "Retry Failed".to_string(),
            batch_sectors: 1000,
            max_retries: 2,
            power_cycle_on_error: true,
            skip_completed: true,
            target_status: Some(vec!["partial".to_string(), "failed".to_string()]),
            consistency_check: false,
            direction: ReadDirection::Reverse,
        },
        PassConfig {
            name: "Aggressive".to_string(),
            batch_sectors: 100,
            max_retries: 5,
            power_cycle_on_error: true,
            skip_completed: true,
            target_status: Some(vec!["partial".to_string(), "failed".to_string()]),
            consistency_check: false,
            direction: ReadDirection::Alternating,
        },
        PassConfig {
            name: "Final Verification".to_string(),
            batch_sectors: 100,
            max_retries: 3,
            power_cycle_on_error: true,
            skip_completed: false,
            target_status: None,
            consistency_check: true,
            direction: ReadDirection::Forward,
        },
    ]
}

/// History of all passes run on this recovery session
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassHistory {
    /// All pass runs (append-only)
    pub runs: Vec<PassRun>,
    /// Best result per chunk (chunk_id -> best status achieved)
    pub best_status: HashMap<u32, ChunkStatus>,
    /// Total sectors recovered across all passes
    pub total_sectors_recovered: u64,
}

impl Default for PassHistory {
    fn default() -> Self {
        Self {
            runs: Vec::new(),
            best_status: HashMap::new(),
            total_sectors_recovered: 0,
        }
    }
}

impl PassHistory {
    /// Load from file or create new
    pub fn load_or_create(path: &Path) -> Result<Self> {
        if path.exists() {
            let content = fs::read_to_string(path)
                .context("Failed to read pass history")?;
            serde_json::from_str(&content)
                .context("Failed to parse pass history")
        } else {
            Ok(Self::default())
        }
    }

    /// Save to file
    pub fn save(&self, path: &Path) -> Result<()> {
        let content = serde_json::to_string_pretty(self)?;
        fs::write(path, content)?;
        Ok(())
    }

    /// Record a completed pass run
    pub fn record_run(&mut self, run: PassRun) {
        // Update best status for each chunk
        for (chunk_id, status) in &run.chunk_results {
            let current_best = self.best_status.get(chunk_id).copied();
            if Self::is_better_status(*status, current_best) {
                self.best_status.insert(*chunk_id, *status);
            }
        }
        self.total_sectors_recovered += run.sectors_recovered;
        self.runs.push(run);
    }

    /// Check if new status is better than current
    fn is_better_status(new: ChunkStatus, current: Option<ChunkStatus>) -> bool {
        match current {
            None => true,
            Some(ChunkStatus::Complete) => false, // Complete is best
            Some(ChunkStatus::Partial) => new == ChunkStatus::Complete,
            Some(ChunkStatus::Failed) => new == ChunkStatus::Complete || new == ChunkStatus::Partial,
            Some(ChunkStatus::Pending) => new != ChunkStatus::Pending,
            Some(ChunkStatus::InProgress) => new == ChunkStatus::Complete || new == ChunkStatus::Partial,
        }
    }

    /// Get the next recommended pass number
    pub fn next_pass_number(&self) -> u8 {
        self.runs.len() as u8 + 1
    }

    /// Get chunks that still need work
    pub fn chunks_needing_work(&self, total_chunks: u32) -> Vec<u32> {
        (0..total_chunks)
            .filter(|id| {
                match self.best_status.get(id) {
                    None | Some(ChunkStatus::Pending) | Some(ChunkStatus::Failed) | Some(ChunkStatus::Partial) => true,
                    Some(ChunkStatus::Complete) => false,
                    Some(ChunkStatus::InProgress) => true,
                }
            })
            .collect()
    }
}

/// Record of a single pass execution
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassRun {
    /// Pass number (1-based)
    pub pass_number: u8,
    /// Pass name/type
    pub pass_name: String,
    /// Configuration used
    pub config: PassConfig,
    /// When this pass started
    pub started_at: DateTime<Utc>,
    /// When this pass completed
    pub completed_at: DateTime<Utc>,
    /// Duration in milliseconds
    pub duration_ms: u64,
    /// Chunks processed in this pass
    pub chunks_processed: u32,
    /// Chunks newly completed in this pass
    pub chunks_completed: u32,
    /// Sectors recovered in this pass
    pub sectors_recovered: u64,
    /// Sectors that failed in this pass
    pub sectors_failed: u64,
    /// Power cycles performed
    pub power_cycles: u32,
    /// Per-chunk results
    pub chunk_results: HashMap<u32, ChunkStatus>,
}

/// Selector for which chunks to process in a pass
#[derive(Debug, Clone)]
pub struct ChunkSelector {
    /// Only process chunks with these statuses
    pub target_status: Option<Vec<ChunkStatus>>,
    /// Skip chunks marked complete
    pub skip_completed: bool,
    /// Specific chunk range
    pub from_chunk: Option<u32>,
    pub to_chunk: Option<u32>,
    /// Process in reverse order
    pub reverse: bool,
}

impl ChunkSelector {
    /// Create from PassConfig
    pub fn from_config(config: &PassConfig) -> Self {
        let target_status = config.target_status.as_ref().map(|statuses| {
            statuses.iter().filter_map(|s| match s.as_str() {
                "pending" => Some(ChunkStatus::Pending),
                "partial" => Some(ChunkStatus::Partial),
                "failed" => Some(ChunkStatus::Failed),
                "complete" => Some(ChunkStatus::Complete),
                _ => None,
            }).collect()
        });

        Self {
            target_status,
            skip_completed: config.skip_completed,
            from_chunk: None,
            to_chunk: None,
            reverse: config.direction == ReadDirection::Reverse,
        }
    }

    /// Select chunks to process based on criteria
    pub fn select_chunks(
        &self,
        total_chunks: u32,
        meta_dir: &Path,
    ) -> Result<Vec<u32>> {
        let from = self.from_chunk.unwrap_or(0);
        let to = self.to_chunk.unwrap_or(total_chunks - 1);

        let mut chunks: Vec<u32> = (from..=to).collect();

        // Filter based on status
        chunks.retain(|&chunk_id| {
            let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));

            let status = if let Ok(content) = fs::read_to_string(&meta_path) {
                if let Ok(meta) = serde_json::from_str::<ChunkMeta>(&content) {
                    meta.status
                } else {
                    ChunkStatus::Pending
                }
            } else {
                ChunkStatus::Pending
            };

            // Skip completed if requested
            if self.skip_completed && status == ChunkStatus::Complete {
                return false;
            }

            // Filter by target status if specified
            if let Some(ref targets) = self.target_status {
                return targets.contains(&status);
            }

            true
        });

        // Apply direction
        if self.reverse {
            chunks.reverse();
        }

        Ok(chunks)
    }
}

/// Merge strategy for chunk data
#[derive(Debug, Clone, Copy)]
pub enum MergeStrategy {
    /// Keep existing data, only fill gaps
    FillGaps,
    /// Keep best data (more sectors OK = better)
    KeepBest,
    /// Always use new data if it has more sectors
    PreferNew,
}

/// Merge new chunk data with existing, keeping best result
pub fn merge_chunk_data(
    chunk_id: u32,
    existing_path: &Path,
    new_data: &[u8],
    new_sectors_ok: u64,
    sector_size: u32,
    strategy: MergeStrategy,
) -> Result<MergeResult> {
    // If no existing file, just use new data
    if !existing_path.exists() {
        return Ok(MergeResult {
            data: new_data.to_vec(),
            sectors_ok: new_sectors_ok,
            source: MergeSource::New,
        });
    }

    let existing_data = fs::read(existing_path)
        .context("Failed to read existing chunk")?;
    let existing_sectors_ok = existing_data.len() as u64 / sector_size as u64;

    match strategy {
        MergeStrategy::FillGaps => {
            // Use new data only for sectors we didn't have before
            if new_data.len() > existing_data.len() {
                // New data is larger, copy existing over new
                let mut merged = new_data.to_vec();
                merged[..existing_data.len()].copy_from_slice(&existing_data);
                let merged_len = merged.len();
                Ok(MergeResult {
                    data: merged,
                    sectors_ok: (merged_len as u64 / sector_size as u64),
                    source: MergeSource::Merged,
                })
            } else {
                // Keep existing
                Ok(MergeResult {
                    data: existing_data,
                    sectors_ok: existing_sectors_ok,
                    source: MergeSource::Existing,
                })
            }
        }
        MergeStrategy::KeepBest | MergeStrategy::PreferNew => {
            // Keep whichever has more data
            if new_data.len() >= existing_data.len() {
                Ok(MergeResult {
                    data: new_data.to_vec(),
                    sectors_ok: new_sectors_ok,
                    source: MergeSource::New,
                })
            } else {
                Ok(MergeResult {
                    data: existing_data,
                    sectors_ok: existing_sectors_ok,
                    source: MergeSource::Existing,
                })
            }
        }
    }
}

/// Result of merging chunk data
#[derive(Debug)]
pub struct MergeResult {
    pub data: Vec<u8>,
    pub sectors_ok: u64,
    pub source: MergeSource,
}

/// Source of merged data
#[derive(Debug, Clone, Copy)]
pub enum MergeSource {
    New,
    Existing,
    Merged,
}

/// Merge chunk metadata, keeping best information
pub fn merge_chunk_meta(existing: &ChunkMeta, new_result: &ChunkMeta) -> ChunkMeta {
    let mut merged = existing.clone();

    // Update timestamps
    merged.updated_at = Utc::now();
    merged.total_attempts += 1;

    // Keep the better status
    if is_better_chunk_status(new_result.status, existing.status) {
        merged.status = new_result.status;
    }

    // Keep the higher sectors_ok count
    if new_result.sectors_ok > existing.sectors_ok {
        merged.sectors_ok = new_result.sectors_ok;
    }

    // Merge failed sectors (union of both, minus any now succeeded)
    let succeeded_sectors: std::collections::HashSet<u64> =
        (existing.start_sector..existing.start_sector + existing.sectors_ok).collect();

    merged.sectors_failed = existing.sectors_failed.iter()
        .chain(new_result.sectors_failed.iter())
        .filter(|s| !succeeded_sectors.contains(s))
        .copied()
        .collect::<std::collections::HashSet<_>>()
        .into_iter()
        .collect();
    merged.sectors_failed.sort();

    // Merge uncertain sectors
    let mut uncertain_map: HashMap<u64, UncertainSector> = existing.sectors_uncertain
        .iter()
        .map(|u| (u.sector, u.clone()))
        .collect();
    for u in &new_result.sectors_uncertain {
        uncertain_map.entry(u.sector)
            .and_modify(|e| {
                if u.confidence > e.confidence {
                    *e = u.clone();
                }
                e.variants_saved = e.variants_saved.max(u.variants_saved);
            })
            .or_insert(u.clone());
    }
    merged.sectors_uncertain = uncertain_map.into_values().collect();
    merged.sectors_uncertain.sort_by_key(|u| u.sector);

    // Append read times
    merged.read_times_ms.extend(&new_result.read_times_ms);
    merged.power_cycles += new_result.power_cycles;

    // Update checksum if we got complete
    if new_result.status == ChunkStatus::Complete {
        merged.checksum = new_result.checksum;
        merged.completed_at = Some(Utc::now());
        merged.completed_in_pass = new_result.completed_in_pass;
    }

    merged
}

use crate::chunk::UncertainSector;

fn is_better_chunk_status(new: ChunkStatus, old: ChunkStatus) -> bool {
    match old {
        ChunkStatus::Complete => false,
        ChunkStatus::Partial => new == ChunkStatus::Complete,
        ChunkStatus::Failed => new == ChunkStatus::Complete || new == ChunkStatus::Partial,
        ChunkStatus::Pending => new != ChunkStatus::Pending,
        ChunkStatus::InProgress => new == ChunkStatus::Complete || new == ChunkStatus::Partial,
    }
}

/// Load existing chunk metadata or create new
pub fn load_or_create_chunk_meta(
    chunk_id: u32,
    start_sector: u64,
    end_sector: u64,
    meta_dir: &Path,
) -> Result<ChunkMeta> {
    let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));

    if meta_path.exists() {
        let content = fs::read_to_string(&meta_path)?;
        Ok(serde_json::from_str(&content)?)
    } else {
        Ok(ChunkMeta::new(chunk_id, start_sector, end_sector))
    }
}

/// Save chunk metadata
pub fn save_chunk_meta(meta: &ChunkMeta, meta_dir: &Path) -> Result<()> {
    let meta_path = meta_dir.join(format!("{:06}.json", meta.chunk_id));
    let content = serde_json::to_string_pretty(meta)?;
    fs::write(&meta_path, content)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_better_status() {
        assert!(PassHistory::is_better_status(ChunkStatus::Complete, None));
        assert!(PassHistory::is_better_status(ChunkStatus::Complete, Some(ChunkStatus::Partial)));
        assert!(PassHistory::is_better_status(ChunkStatus::Partial, Some(ChunkStatus::Failed)));
        assert!(!PassHistory::is_better_status(ChunkStatus::Partial, Some(ChunkStatus::Complete)));
        assert!(!PassHistory::is_better_status(ChunkStatus::Failed, Some(ChunkStatus::Partial)));
    }

    #[test]
    fn test_default_passes() {
        let passes = default_passes();
        assert_eq!(passes.len(), 4);
        assert_eq!(passes[0].name, "Quick Scan");
        assert_eq!(passes[1].name, "Retry Failed");
        assert_eq!(passes[2].name, "Aggressive");
        assert_eq!(passes[3].name, "Final Verification");
    }
}
