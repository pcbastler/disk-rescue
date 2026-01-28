//! Device information retrieval

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

use crate::config::DeviceType;

/// Information about a storage device
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub path: PathBuf,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub device_type: DeviceType,
    pub logical_sector_size: u32,
    pub physical_sector_size: u32,
    pub total_sectors: u64,
    pub total_bytes: u64,
    pub rotation_rate: Option<u32>, // 0 = SSD, >0 = HDD RPM
}

impl DeviceInfo {
    /// Retrieve device information from the system
    pub fn from_path(_path: &std::path::Path) -> anyhow::Result<Self> {
        // TODO: Implement device info retrieval using ioctl and sysfs
        todo!("Device info retrieval not yet implemented")
    }
}
