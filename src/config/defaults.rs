//! Default configuration values

use std::path::PathBuf;

use super::types::*;

/// Create a default configuration
pub fn default_config() -> Config {
    Config {
        device: DeviceConfig {
            path: PathBuf::from("/dev/sdb"),
            sector_size: None,
            total_sectors: None,
            device_type: None,
            read_mode: ReadMode::Direct,
        },
        output: OutputConfig {
            directory: PathBuf::from("/mnt/recovery"),
            sectors_per_chunk: 200_000,
            bad_sector_fill: 0x00,
            sparse_output: false,
            chunks_per_directory: 1000,
        },
        power: PowerConfig::default(),
        timing: TimingConfig::default(),
        recovery: RecoveryConfig::default(),
        logging: LoggingConfig::default(),
        passes: default_passes(),
    }
}

/// Default recovery passes
pub fn default_passes() -> Vec<PassConfig> {
    vec![
        PassConfig {
            name: "Fast Scan".to_string(),
            batch_sectors: 10_000,
            max_retries: 1,
            power_cycle_on_error: true,
            skip_completed: true,
            target_status: None,
            consistency_check: false,
            direction: ReadDirection::Forward,
        },
        PassConfig {
            name: "Medium Retry".to_string(),
            batch_sectors: 1_000,
            max_retries: 3,
            power_cycle_on_error: true,
            skip_completed: true,
            target_status: Some(vec!["partial".to_string(), "failed".to_string()]),
            consistency_check: false,
            direction: ReadDirection::Forward,
        },
        PassConfig {
            name: "Fine Recovery".to_string(),
            batch_sectors: 100,
            max_retries: 5,
            power_cycle_on_error: true,
            skip_completed: true,
            target_status: Some(vec!["partial".to_string(), "failed".to_string()]),
            consistency_check: false,
            direction: ReadDirection::Reverse,
        },
        PassConfig {
            name: "Sector-by-Sector".to_string(),
            batch_sectors: 1,
            max_retries: 10,
            power_cycle_on_error: true,
            skip_completed: true,
            target_status: Some(vec!["partial".to_string(), "failed".to_string()]),
            consistency_check: true,
            direction: ReadDirection::Alternating,
        },
    ]
}
