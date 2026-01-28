//! Device information retrieval

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Read;
use std::os::unix::fs::FileTypeExt;
use std::path::{Path, PathBuf};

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

// ioctl constants for Linux block devices
#[cfg(target_os = "linux")]
mod ioctl {
    use nix::libc::{c_int, c_ulong};

    // Block device ioctls
    pub const BLKGETSIZE64: c_ulong = 0x80081272; // Get size in bytes
    pub const BLKSSZGET: c_int = 0x1268; // Get logical sector size
    pub const BLKPBSZGET: c_ulong = 0x127B; // Get physical sector size

    nix::ioctl_read!(blk_getsize64, 0x12, 0x72, u64);
    nix::ioctl_read!(blk_get_ss, 0x12, 0x68, c_int);
    nix::ioctl_read!(blk_get_pbsz, 0x12, 0x7B, c_int);
}

impl DeviceInfo {
    /// Retrieve device information from the system
    ///
    /// Works with both block devices (/dev/sdX) and regular files (disk images)
    pub fn from_path(path: &Path) -> Result<Self> {
        let metadata = fs::metadata(path)
            .with_context(|| format!("Failed to get metadata for {:?}", path))?;

        let file_type = metadata.file_type();

        if file_type.is_file() {
            Self::from_file(path, &metadata)
        } else if file_type.is_block_device() {
            Self::from_block_device(path)
        } else {
            bail!(
                "Path {:?} is neither a regular file nor a block device",
                path
            );
        }
    }

    /// Get info from a regular file (disk image)
    fn from_file(path: &Path, metadata: &fs::Metadata) -> Result<Self> {
        let total_bytes = metadata.len();
        let logical_sector_size = 512; // Default for files
        let total_sectors = total_bytes / logical_sector_size as u64;

        Ok(Self {
            path: path.to_path_buf(),
            model: Some("Disk Image".to_string()),
            serial: None,
            firmware: None,
            device_type: DeviceType::File,
            logical_sector_size,
            physical_sector_size: logical_sector_size,
            total_sectors,
            total_bytes,
            rotation_rate: None,
        })
    }

    /// Get info from a block device
    #[cfg(target_os = "linux")]
    fn from_block_device(path: &Path) -> Result<Self> {
        use std::os::unix::io::AsRawFd;

        let file = File::open(path)
            .with_context(|| format!("Failed to open block device {:?}", path))?;

        let fd = file.as_raw_fd();

        // Get device size
        let mut size: u64 = 0;
        unsafe {
            ioctl::blk_getsize64(fd, &mut size)
                .with_context(|| "Failed to get block device size")?;
        }

        // Get logical sector size
        let mut logical_ss: libc::c_int = 512;
        unsafe {
            let _ = ioctl::blk_get_ss(fd, &mut logical_ss);
        }

        // Get physical sector size
        let mut physical_ss: libc::c_int = logical_ss;
        unsafe {
            let _ = ioctl::blk_get_pbsz(fd, &mut physical_ss);
        }

        let total_sectors = size / logical_ss as u64;

        // Try to get device name (e.g., "sda" from "/dev/sda")
        let device_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .map(|s| s.to_string());

        // Read additional info from sysfs
        let (model, serial, firmware, rotation_rate, device_type) =
            if let Some(ref name) = device_name {
                Self::read_sysfs_info(name)
            } else {
                (None, None, None, None, DeviceType::Unknown)
            };

        Ok(Self {
            path: path.to_path_buf(),
            model,
            serial,
            firmware,
            device_type,
            logical_sector_size: logical_ss as u32,
            physical_sector_size: physical_ss as u32,
            total_sectors,
            total_bytes: size,
            rotation_rate,
        })
    }

    /// Fallback for non-Linux systems
    #[cfg(not(target_os = "linux"))]
    fn from_block_device(path: &Path) -> Result<Self> {
        bail!(
            "Block device detection is only supported on Linux. Path: {:?}",
            path
        );
    }

    /// Read device information from sysfs
    #[cfg(target_os = "linux")]
    fn read_sysfs_info(
        device_name: &str,
    ) -> (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<u32>,
        DeviceType,
    ) {
        // Handle partition names (e.g., "sda1" -> "sda")
        let base_name: String = device_name
            .chars()
            .take_while(|c| !c.is_ascii_digit())
            .collect();

        let base_name = if base_name.is_empty() {
            device_name
        } else {
            &base_name
        };

        let sysfs_path = PathBuf::from("/sys/block").join(base_name);

        // Read model
        let model = Self::read_sysfs_file(&sysfs_path.join("device/model"));

        // Read serial (might be in different locations)
        let serial = Self::read_sysfs_file(&sysfs_path.join("device/serial"))
            .or_else(|| Self::read_sysfs_file(&sysfs_path.join("device/wwid")));

        // Read firmware revision
        let firmware = Self::read_sysfs_file(&sysfs_path.join("device/rev"))
            .or_else(|| Self::read_sysfs_file(&sysfs_path.join("device/firmware_rev")));

        // Read rotation rate (0 = SSD, >0 = HDD)
        let rotation_rate = Self::read_sysfs_file(&sysfs_path.join("queue/rotational"))
            .and_then(|s| s.parse::<u32>().ok())
            .map(|r| if r == 0 { 0 } else { 7200 }); // Assume 7200 RPM if rotational

        // Determine device type
        let device_type = Self::detect_device_type(base_name, rotation_rate);

        (model, serial, firmware, rotation_rate, device_type)
    }

    /// Read a sysfs file and return trimmed content
    #[cfg(target_os = "linux")]
    fn read_sysfs_file(path: &Path) -> Option<String> {
        let mut content = String::new();
        File::open(path)
            .ok()?
            .read_to_string(&mut content)
            .ok()?;
        let trimmed = content.trim().to_string();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    }

    /// Detect device type based on name and characteristics
    #[cfg(target_os = "linux")]
    fn detect_device_type(device_name: &str, rotation_rate: Option<u32>) -> DeviceType {
        // Check for NVMe
        if device_name.starts_with("nvme") {
            return DeviceType::Nvme;
        }

        // Check for USB (via sysfs)
        let sysfs_path = PathBuf::from("/sys/block").join(device_name);
        if let Ok(link) = fs::read_link(&sysfs_path) {
            let link_str = link.to_string_lossy();
            if link_str.contains("/usb") {
                return DeviceType::Usb;
            }
        }

        // Check rotation rate for SSD vs HDD
        match rotation_rate {
            Some(0) => DeviceType::SataSsd,
            Some(_) => DeviceType::SataHdd,
            None => DeviceType::Unknown,
        }
    }

    /// Format device info for display
    pub fn summary(&self) -> String {
        let size_gb = self.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        let model = self.model.as_deref().unwrap_or("Unknown");

        format!(
            "{} ({:.2} GB, {} sectors, {}-byte sectors, {:?})",
            model, size_gb, self.total_sectors, self.logical_sector_size, self.device_type
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_file_device_info() {
        // Create a temporary file with known size
        let mut temp_file = NamedTempFile::new().unwrap();
        let data = vec![0u8; 1024 * 1024]; // 1 MB
        temp_file.write_all(&data).unwrap();
        temp_file.flush().unwrap();

        let info = DeviceInfo::from_path(temp_file.path()).unwrap();

        assert_eq!(info.total_bytes, 1024 * 1024);
        assert_eq!(info.logical_sector_size, 512);
        assert_eq!(info.total_sectors, 2048); // 1MB / 512
        assert_eq!(info.device_type, DeviceType::File);
    }

    #[test]
    fn test_summary() {
        let info = DeviceInfo {
            path: PathBuf::from("/dev/sda"),
            model: Some("Test Device".to_string()),
            serial: None,
            firmware: None,
            device_type: DeviceType::SataSsd,
            logical_sector_size: 512,
            physical_sector_size: 4096,
            total_sectors: 1000000,
            total_bytes: 512000000,
            rotation_rate: Some(0),
        };

        let summary = info.summary();
        assert!(summary.contains("Test Device"));
        assert!(summary.contains("SataSsd"));
    }
}
