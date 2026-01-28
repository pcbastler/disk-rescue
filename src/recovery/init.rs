//! Recovery session initialization
//!
//! Creates the output directory structure and initial state for a recovery session.

use anyhow::{bail, Context, Result};
use std::fs;
use std::path::{Path, PathBuf};
use tracing::info;

use crate::chunk::ChunkMeta;
use crate::config::{
    Config, DeviceConfig, OutputConfig, PowerConfig, TimingConfig,
    RecoveryConfig, LoggingConfig, ReadMode, save_config,
};
use crate::device::DeviceInfo;
use crate::recovery::{RecoveryState, default_passes};

/// Options for initializing a recovery session
pub struct InitOptions {
    /// Path to device or image file
    pub device_path: PathBuf,
    /// Output directory for recovery data
    pub output_dir: PathBuf,
    /// Sector size (None = auto-detect)
    pub sector_size: Option<u32>,
    /// Sectors per chunk
    pub sectors_per_chunk: u64,
    /// First sector to recover (device-absolute)
    pub start_sector: u64,
    /// Last sector to recover (None = last sector of device)
    pub end_sector: Option<u64>,
    /// Read mode
    pub read_mode: ReadMode,
    /// USB hub for power control
    pub usb_hub: Option<String>,
    /// USB port for power control
    pub usb_port: Option<u8>,
}

/// Result of initialization
pub struct InitResult {
    /// Session ID
    pub session_id: uuid::Uuid,
    /// Device information
    pub device_info: DeviceInfo,
    /// First sector of recovery range (device-absolute)
    pub start_sector: u64,
    /// Last sector of recovery range (device-absolute)
    pub end_sector: u64,
    /// Total number of chunks
    pub total_chunks: u32,
    /// Path to state file
    pub state_path: PathBuf,
}

/// Initialize a new recovery session
pub fn init_session(options: InitOptions) -> Result<InitResult> {
    // Step 1: Check device exists and get absolute path
    let device_path = options.device_path.canonicalize()
        .with_context(|| format!("Device not found: {:?}", options.device_path))?;

    // Step 2: Get device info
    info!("Detecting device information...");
    let device_info = DeviceInfo::from_path(&device_path)
        .context("Failed to get device information")?;

    info!("Device: {}", device_info.summary());

    // Step 3: Determine sector size
    let sector_size = options.sector_size.unwrap_or(device_info.logical_sector_size);

    // Step 4: Validate and determine sector range
    let start_sector = options.start_sector;
    let end_sector = options.end_sector.unwrap_or(device_info.total_sectors.saturating_sub(1));

    if start_sector >= device_info.total_sectors {
        bail!(
            "start_sector {} exceeds device size ({} sectors)",
            start_sector, device_info.total_sectors
        );
    }
    if end_sector >= device_info.total_sectors {
        bail!(
            "end_sector {} exceeds device size ({} sectors)",
            end_sector, device_info.total_sectors
        );
    }
    if end_sector < start_sector {
        bail!(
            "end_sector {} is before start_sector {}",
            end_sector, start_sector
        );
    }

    let range_sectors = end_sector - start_sector + 1;
    info!(
        "Recovery range: sectors {}-{} ({} sectors, {:.2} GB)",
        start_sector, end_sector, range_sectors,
        (range_sectors * sector_size as u64) as f64 / (1024.0 * 1024.0 * 1024.0)
    );

    // Step 5: Check output directory
    if options.output_dir.exists() {
        let state_path = options.output_dir.join("state.json");
        if state_path.exists() {
            bail!(
                "Recovery session already exists in {:?}. Use 'run' to resume or delete the directory to start fresh.",
                options.output_dir
            );
        }
    }

    // Step 6: Create directory structure
    info!("Creating output directory structure...");
    create_directory_structure(&options.output_dir)?;

    // Step 7: Create initial state with sector range
    let mut state = RecoveryState::new(
        range_sectors,
        sector_size,
        options.sectors_per_chunk,
        start_sector,
        end_sector,
    );
    state.device_info = Some(device_info.clone());

    // Step 8: Create config for this session
    let config = Config {
        device: DeviceConfig {
            path: device_path.clone(),
            sector_size: Some(sector_size),
            total_sectors: Some(device_info.total_sectors),
            device_type: None,
            read_mode: options.read_mode,
        },
        output: OutputConfig {
            directory: options.output_dir.clone(),
            sectors_per_chunk: options.sectors_per_chunk,
            bad_sector_fill: 0x00,
            sparse_output: false,
            chunks_per_directory: 1000, // Default: organize chunks into subdirectories
        },
        power: PowerConfig {
            enabled: options.usb_hub.is_some(),
            usb_hub: options.usb_hub.clone().unwrap_or_default(),
            usb_port: options.usb_port.unwrap_or(0),
            power_off_ms: 2000,
            power_on_wait_ms: 1000,
            device_timeout_ms: 30000,
            min_cycle_interval_ms: 5000,
        },
        timing: TimingConfig::default(),
        recovery: RecoveryConfig::default(),
        logging: LoggingConfig::default(),
        passes: default_passes(),
    };

    // Save config.toml to recovery directory
    let config_path = options.output_dir.join("config.toml");
    save_config(&config, &config_path)
        .context("Failed to save session config")?;
    info!("Created config file: {:?}", config_path);

    // Store config snapshot in state for forensic record
    state.config_snapshot = Some(config);

    // Step 9: Save state
    let state_path = options.output_dir.join("state.json");
    state.save(&state_path).context("Failed to save state")?;

    info!("Session initialized: {}", state.session_id);
    info!("Recovery range: sectors {}-{}", state.start_sector, state.end_sector);
    info!("Sectors in range: {}", state.total_sectors);
    info!("Sectors per chunk: {}", state.sectors_per_chunk);
    info!("Total chunks: {}", state.total_chunks);

    // Step 10: Create initial chunk metadata
    info!("Creating chunk metadata...");
    create_chunk_metadata(&options.output_dir, &state)?;

    Ok(InitResult {
        session_id: state.session_id,
        device_info,
        start_sector: state.start_sector,
        end_sector: state.end_sector,
        total_chunks: state.total_chunks,
        state_path,
    })
}

/// Create the output directory structure
fn create_directory_structure(output_dir: &Path) -> Result<()> {
    // Main directories
    let dirs = [
        output_dir.to_path_buf(),
        output_dir.join("chunks"),
        output_dir.join("meta"),
        output_dir.join("logs"),
        output_dir.join("variants"),
        output_dir.join("reports"),
    ];

    for dir in &dirs {
        fs::create_dir_all(dir)
            .with_context(|| format!("Failed to create directory: {:?}", dir))?;
    }

    Ok(())
}

/// Create initial chunk metadata files
fn create_chunk_metadata(output_dir: &Path, state: &RecoveryState) -> Result<()> {
    let meta_dir = output_dir.join("meta");

    for chunk_id in 0..state.total_chunks {
        // Calculate chunk-relative offsets first
        let chunk_offset = chunk_id as u64 * state.sectors_per_chunk;
        let chunk_end_offset = ((chunk_id as u64 + 1) * state.sectors_per_chunk - 1)
            .min(state.total_sectors.saturating_sub(1));

        // Convert to absolute device sectors
        let start_sector = state.start_sector + chunk_offset;
        let end_sector = state.start_sector + chunk_end_offset;

        let meta = ChunkMeta::new(chunk_id, start_sector, end_sector);

        let meta_path = meta_dir.join(format!("{:06}.json", chunk_id));
        let content = serde_json::to_string_pretty(&meta)
            .context("Failed to serialize chunk metadata")?;
        fs::write(&meta_path, content)
            .with_context(|| format!("Failed to write {:?}", meta_path))?;
    }

    Ok(())
}

/// Check if a recovery session exists in the given directory
pub fn session_exists(output_dir: &Path) -> bool {
    output_dir.join("state.json").exists()
}

/// Load an existing session
pub fn load_session(output_dir: &Path) -> Result<RecoveryState> {
    let state_path = output_dir.join("state.json");
    RecoveryState::load(&state_path).context("Failed to load recovery state")
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;
    use std::io::Write;

    #[test]
    fn test_init_session() {
        // Create a temp directory and a test "device" file
        let temp_dir = TempDir::new().unwrap();
        let device_path = temp_dir.path().join("test_device.img");
        let output_dir = temp_dir.path().join("recovery");

        // Create a 1MB test file
        let mut file = fs::File::create(&device_path).unwrap();
        file.write_all(&vec![0u8; 1024 * 1024]).unwrap();

        let options = InitOptions {
            device_path,
            output_dir: output_dir.clone(),
            sector_size: None,
            sectors_per_chunk: 1000,
            start_sector: 0,
            end_sector: None,
            read_mode: ReadMode::Buffered,
            usb_hub: None,
            usb_port: None,
        };

        let result = init_session(options).unwrap();

        // Check result
        assert!(result.total_chunks > 0);
        assert!(result.state_path.exists());

        // Check directories were created
        assert!(output_dir.join("chunks").exists());
        assert!(output_dir.join("meta").exists());
        assert!(output_dir.join("logs").exists());

        // Check state can be loaded
        let state = load_session(&output_dir).unwrap();
        assert_eq!(state.session_id, result.session_id);
    }

    #[test]
    fn test_session_exists() {
        let temp_dir = TempDir::new().unwrap();
        assert!(!session_exists(temp_dir.path()));

        // Create state file
        fs::write(temp_dir.path().join("state.json"), "{}").unwrap();
        assert!(session_exists(temp_dir.path()));
    }
}
