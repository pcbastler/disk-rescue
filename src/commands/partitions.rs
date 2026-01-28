//! Partitions command - list partitions on a device

use anyhow::{Context, Result};
use std::path::PathBuf;
use std::time::Duration;
use tracing::info;

use crate::cli::resolve_device;
use crate::config::ReadMode;
use crate::device::{DeviceInfo, SectorReader, detect_partitions, print_partition_table, PartitionDetectConfig};

pub fn run(
    directory: Option<PathBuf>,
    device: Option<PathBuf>,
    timeout: u64,
    attempts: u32,
) -> Result<()> {
    let device_path = resolve_device(device, directory)?;

    info!("Detecting partitions on {:?}", device_path);

    let device_info = DeviceInfo::from_path(&device_path)
        .context("Failed to get device information")?;

    println!("Device: {:?}", device_path);
    println!("Size:   {:.2} GB ({} sectors)",
        device_info.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0),
        device_info.total_sectors);
    println!();

    let mut reader = SectorReader::new(
        &device_path,
        device_info.logical_sector_size,
        ReadMode::Direct.into(),
    );
    reader.open().context("Failed to open device")?;

    let detect_config = PartitionDetectConfig {
        read_timeout: Duration::from_secs(timeout),
        read_attempts: attempts,
        retry_delay: Duration::from_millis(100),
    };

    let table = detect_partitions(&mut reader, device_info.logical_sector_size, &detect_config)
        .context("Failed to detect partitions")?;

    print_partition_table(&table, device_info.logical_sector_size);

    Ok(())
}
