//! Recovery status display
//!
//! Shows the current state of a recovery session.

use anyhow::{Context, Result};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

use crate::chunk::{ChunkMeta, ChunkStatus};
use crate::recovery::RecoveryState;

/// Summary of recovery status
#[derive(Debug)]
pub struct RecoveryStatus {
    pub session_id: String,
    pub device_path: String,
    pub total_bytes: u64,
    pub total_sectors: u64,
    pub total_chunks: u32,
    pub chunks_pending: u32,
    pub chunks_complete: u32,
    pub chunks_partial: u32,
    pub chunks_failed: u32,
    pub chunks_in_progress: u32,
    pub sectors_ok: u64,
    pub sectors_failed: u64,
    pub bytes_recovered: u64,
    pub percent_complete: f64,
}

/// Get the status of a recovery session
pub fn get_status(output_dir: &Path) -> Result<RecoveryStatus> {
    let state_path = output_dir.join("state.json");
    let state = RecoveryState::load(&state_path)
        .context("Failed to load recovery state")?;

    let meta_dir = output_dir.join("meta");
    let chunk_statuses = load_chunk_statuses(&meta_dir, state.total_chunks)?;

    // Count chunks by status
    let mut chunks_pending = 0u32;
    let mut chunks_complete = 0u32;
    let mut chunks_partial = 0u32;
    let mut chunks_failed = 0u32;
    let mut chunks_in_progress = 0u32;
    let mut sectors_ok = 0u64;
    let mut sectors_failed = 0u64;

    for (_, meta) in &chunk_statuses {
        match meta.status {
            ChunkStatus::Pending => chunks_pending += 1,
            ChunkStatus::Complete => {
                chunks_complete += 1;
                sectors_ok += meta.sector_count();
            }
            ChunkStatus::Partial => {
                chunks_partial += 1;
                sectors_ok += meta.sectors_ok;
                sectors_failed += meta.sectors_failed.len() as u64;
            }
            ChunkStatus::Failed => {
                chunks_failed += 1;
                sectors_failed += meta.sector_count();
            }
            ChunkStatus::InProgress => chunks_in_progress += 1,
        }
    }

    let bytes_recovered = sectors_ok * state.sector_size as u64;
    let total_bytes = state.total_sectors * state.sector_size as u64;
    let percent_complete = if state.total_chunks > 0 {
        (chunks_complete as f64 / state.total_chunks as f64) * 100.0
    } else {
        0.0
    };

    let device_path = state
        .device_info
        .as_ref()
        .map(|d| d.path.to_string_lossy().to_string())
        .unwrap_or_else(|| "Unknown".to_string());

    Ok(RecoveryStatus {
        session_id: state.session_id.to_string(),
        device_path,
        total_bytes,
        total_sectors: state.total_sectors,
        total_chunks: state.total_chunks,
        chunks_pending,
        chunks_complete,
        chunks_partial,
        chunks_failed,
        chunks_in_progress,
        sectors_ok,
        sectors_failed,
        bytes_recovered,
        percent_complete,
    })
}

/// Load chunk metadata from meta directory
fn load_chunk_statuses(meta_dir: &Path, total_chunks: u32) -> Result<HashMap<u32, ChunkMeta>> {
    let mut statuses = HashMap::new();

    for chunk_id in 0..total_chunks {
        let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
        if meta_path.exists() {
            let content = fs::read_to_string(&meta_path)
                .with_context(|| format!("Failed to read {:?}", meta_path))?;
            let meta: ChunkMeta = serde_json::from_str(&content)
                .with_context(|| format!("Failed to parse {:?}", meta_path))?;
            statuses.insert(chunk_id, meta);
        }
    }

    Ok(statuses)
}

/// Print status to console
pub fn print_status(status: &RecoveryStatus) {
    println!("Recovery Status");
    println!("===============");
    println!();
    println!("Session:    {}", status.session_id);
    println!("Device:     {}", status.device_path);
    println!();
    println!("Progress:   {:.1}%", status.percent_complete);
    println!();
    println!("Chunks:");
    println!("  Total:       {:>6}", status.total_chunks);
    println!("  Complete:    {:>6}  ✓", status.chunks_complete);
    println!("  Partial:     {:>6}  ◐", status.chunks_partial);
    println!("  Failed:      {:>6}  ✗", status.chunks_failed);
    println!("  Pending:     {:>6}  ○", status.chunks_pending);
    if status.chunks_in_progress > 0 {
        println!("  In Progress: {:>6}  ◉", status.chunks_in_progress);
    }
    println!();
    println!("Sectors:");
    println!("  Total:       {:>12}", status.total_sectors);
    println!("  Recovered:   {:>12}", status.sectors_ok);
    println!("  Failed:      {:>12}", status.sectors_failed);
    println!();
    println!("Data:");
    println!("  Total:       {:>12} ({:.2} GB)",
        status.total_bytes,
        status.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("  Recovered:   {:>12} ({:.2} GB)",
        status.bytes_recovered,
        status.bytes_recovered as f64 / (1024.0 * 1024.0 * 1024.0));
}

/// Print status as JSON
pub fn print_status_json(status: &RecoveryStatus) -> Result<()> {
    let json = serde_json::json!({
        "session_id": status.session_id,
        "device_path": status.device_path,
        "total_bytes": status.total_bytes,
        "total_sectors": status.total_sectors,
        "total_chunks": status.total_chunks,
        "chunks": {
            "pending": status.chunks_pending,
            "complete": status.chunks_complete,
            "partial": status.chunks_partial,
            "failed": status.chunks_failed,
            "in_progress": status.chunks_in_progress,
        },
        "sectors": {
            "ok": status.sectors_ok,
            "failed": status.sectors_failed,
        },
        "bytes_recovered": status.bytes_recovered,
        "percent_complete": status.percent_complete,
    });

    println!("{}", serde_json::to_string_pretty(&json)?);
    Ok(())
}

/// Get list of chunks with their status (for --chunks flag)
pub fn get_chunk_list(output_dir: &Path) -> Result<Vec<(u32, ChunkStatus)>> {
    let state_path = output_dir.join("state.json");
    let state = RecoveryState::load(&state_path)?;

    let meta_dir = output_dir.join("meta");
    let chunk_statuses = load_chunk_statuses(&meta_dir, state.total_chunks)?;

    let mut list: Vec<(u32, ChunkStatus)> = (0..state.total_chunks)
        .map(|id| {
            let status = chunk_statuses
                .get(&id)
                .map(|m| m.status)
                .unwrap_or(ChunkStatus::Pending);
            (id, status)
        })
        .collect();

    list.sort_by_key(|(id, _)| *id);
    Ok(list)
}

/// Print chunk list
pub fn print_chunk_list(chunks: &[(u32, ChunkStatus)]) {
    println!("Chunk Status List");
    println!("=================");
    println!();

    for (id, status) in chunks {
        let symbol = match status {
            ChunkStatus::Pending => "○",
            ChunkStatus::InProgress => "◉",
            ChunkStatus::Complete => "✓",
            ChunkStatus::Partial => "◐",
            ChunkStatus::Failed => "✗",
        };
        println!("{:>6}: {} {:?}", id, symbol, status);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_percent_complete() {
        let status = RecoveryStatus {
            session_id: "test".to_string(),
            device_path: "/dev/sda".to_string(),
            total_bytes: 1000,
            total_sectors: 100,
            total_chunks: 10,
            chunks_pending: 3,
            chunks_complete: 7,
            chunks_partial: 0,
            chunks_failed: 0,
            chunks_in_progress: 0,
            sectors_ok: 70,
            sectors_failed: 0,
            bytes_recovered: 700,
            percent_complete: 70.0,
        };

        assert_eq!(status.percent_complete, 70.0);
    }
}
