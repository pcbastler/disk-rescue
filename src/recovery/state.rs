//! Recovery state persistence

use anyhow::Result;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

use crate::config::Config;
use crate::device::DeviceInfo;

/// Persistent recovery state
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryState {
    pub version: u8,
    pub session_id: Uuid,
    pub device_info: Option<DeviceInfo>,
    pub config_snapshot: Option<Config>,
    /// Number of sectors in the recovery range
    pub total_sectors: u64,
    pub sector_size: u32,
    pub sectors_per_chunk: u64,
    pub total_chunks: u32,
    /// First sector of recovery range (device-absolute)
    pub start_sector: u64,
    /// Last sector of recovery range (device-absolute, inclusive)
    pub end_sector: u64,
    pub current_pass: u8,
    pub current_chunk: Option<u32>,
    pub started_at: DateTime<Utc>,
    pub last_activity: DateTime<Utc>,
}

impl RecoveryState {
    /// Create new recovery state with sector range
    pub fn new(
        total_sectors: u64,
        sector_size: u32,
        sectors_per_chunk: u64,
        start_sector: u64,
        end_sector: u64,
    ) -> Self {
        let total_chunks = ((total_sectors + sectors_per_chunk - 1) / sectors_per_chunk) as u32;
        let now = Utc::now();

        Self {
            version: 1,
            session_id: Uuid::new_v4(),
            device_info: None,
            config_snapshot: None,
            total_sectors,
            sector_size,
            sectors_per_chunk,
            total_chunks,
            start_sector,
            end_sector,
            current_pass: 1,
            current_chunk: None,
            started_at: now,
            last_activity: now,
        }
    }

    /// Load state from file
    pub fn load(path: &Path) -> Result<Self> {
        let content = std::fs::read_to_string(path)?;
        let state: Self = serde_json::from_str(&content)?;
        Ok(state)
    }

    /// Save state to file
    pub fn save(&self, path: &Path) -> Result<()> {
        let content = serde_json::to_string_pretty(self)?;
        std::fs::write(path, content)?;
        Ok(())
    }
}
