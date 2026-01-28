//! Info command - show device information

use anyhow::Result;
use std::path::PathBuf;

use crate::cli::resolve_device;
use crate::device::DeviceInfo;

pub fn run(directory: Option<PathBuf>, device: Option<PathBuf>) -> Result<()> {
    let device_path = resolve_device(device, directory)?;
    let info = DeviceInfo::from_path(&device_path)?;

    println!("Device Information");
    println!("==================");
    println!("Path:              {:?}", info.path);
    println!("Type:              {:?}", info.device_type);
    println!("Model:             {}", info.model.as_deref().unwrap_or("-"));
    println!("Serial:            {}", info.serial.as_deref().unwrap_or("-"));
    println!("Firmware:          {}", info.firmware.as_deref().unwrap_or("-"));
    println!();
    println!("Size:              {} bytes ({:.2} GB)",
        info.total_bytes,
        info.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("Total Sectors:     {}", info.total_sectors);
    println!("Logical Sector:    {} bytes", info.logical_sector_size);
    println!("Physical Sector:   {} bytes", info.physical_sector_size);

    if let Some(rpm) = info.rotation_rate {
        if rpm == 0 {
            println!("Rotation:          SSD (non-rotational)");
        } else {
            println!("Rotation:          {} RPM", rpm);
        }
    }

    Ok(())
}
