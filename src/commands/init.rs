//! Init command - initialize a new recovery session

use anyhow::{Context, Result};
use std::path::PathBuf;
use tracing::info;

use crate::cli::parse_read_mode;
use crate::device::{DeviceInfo, SectorReader, detect_partitions, print_partition_table, PartitionDetectConfig};
use crate::recovery::{InitOptions, init_session};

pub fn run(
    device: PathBuf,
    output: PathBuf,
    sector_size: Option<u32>,
    sectors_per_chunk: u64,
    start_sector: Option<u64>,
    end_sector: Option<u64>,
    partition: Option<u32>,
    read_mode: String,
    usb_hub: Option<String>,
    usb_port: Option<u8>,
    _no_power_control: bool,
) -> Result<()> {
    info!("Initializing recovery session");

    let read_mode_enum = parse_read_mode(&read_mode);

    // Determine sector range from partition if specified
    let (effective_start, effective_end) = if let Some(part_num) = partition {
        info!("Detecting partition table to find partition {}...", part_num);

        // Get device info for sector size
        let device_info = DeviceInfo::from_path(&device)
            .context("Failed to get device information")?;
        let dev_sector_size = sector_size.unwrap_or(device_info.logical_sector_size);

        // Open device for partition detection
        let mut reader = SectorReader::new(&device, dev_sector_size, read_mode_enum.into());
        reader.open().context("Failed to open device for partition detection")?;

        let detect_config = PartitionDetectConfig::default();
        let table = detect_partitions(&mut reader, dev_sector_size, &detect_config)
            .context("Failed to detect partitions")?;

        println!();
        print_partition_table(&table, dev_sector_size);
        println!();

        let (p_start, p_end) = table.get_partition(part_num)
            .ok_or_else(|| anyhow::anyhow!("Partition {} not found", part_num))?;

        info!("Selected partition {}: sectors {}-{}", part_num, p_start, p_end);
        (p_start, Some(p_end))
    } else {
        (start_sector.unwrap_or(0), end_sector)
    };

    let options = InitOptions {
        device_path: device,
        output_dir: output.clone(),
        sector_size,
        sectors_per_chunk,
        start_sector: effective_start,
        end_sector: effective_end,
        read_mode: read_mode_enum,
        usb_hub,
        usb_port,
    };

    let result = init_session(options)?;

    println!();
    println!("Recovery session initialized successfully!");
    println!("=========================================");
    println!("Session ID:     {}", result.session_id);
    println!("Device:         {:?}", result.device_info.path);
    println!("Device type:    {:?}", result.device_info.device_type);
    println!("Device size:    {} bytes ({:.2} GB)",
        result.device_info.total_bytes,
        result.device_info.total_bytes as f64 / (1024.0 * 1024.0 * 1024.0));
    println!("Sector size:    {} bytes", result.device_info.logical_sector_size);
    println!("Recovery range: sectors {}-{} ({} sectors)",
        result.start_sector, result.end_sector,
        result.end_sector - result.start_sector + 1);
    println!("Range size:     {:.2} GB",
        ((result.end_sector - result.start_sector + 1) * result.device_info.logical_sector_size as u64) as f64
        / (1024.0 * 1024.0 * 1024.0));
    println!("Total chunks:   {}", result.total_chunks);
    println!("Output dir:     {:?}", output);
    println!();
    println!("Next step: Run 'disk-rescue run' from {:?} to start recovery", output);

    Ok(())
}
