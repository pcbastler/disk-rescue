//! Configuration file loading

use anyhow::{Context, Result};
use std::path::Path;

use super::Config;

/// Load configuration from a TOML file
pub fn load_config(path: &Path) -> Result<Config> {
    let content = std::fs::read_to_string(path)
        .with_context(|| format!("Failed to read config file: {:?}", path))?;

    let config: Config = toml::from_str(&content)
        .with_context(|| format!("Failed to parse config file: {:?}", path))?;

    validate_config(&config)?;

    Ok(config)
}

/// Validate configuration values
fn validate_config(config: &Config) -> Result<()> {
    // Validate device path exists (warning only, might not exist yet)
    if !config.device.path.exists() {
        tracing::warn!("Device path does not exist: {:?}", config.device.path);
    }

    // Validate sector size if specified
    if let Some(sector_size) = config.device.sector_size {
        if sector_size != 512 && sector_size != 4096 {
            tracing::warn!(
                "Unusual sector size: {}. Typical values are 512 or 4096.",
                sector_size
            );
        }
    }

    // Validate sectors per chunk
    if config.output.sectors_per_chunk == 0 {
        anyhow::bail!("sectors_per_chunk must be greater than 0");
    }

    // Validate power config if enabled
    if config.power.enabled {
        if config.power.usb_hub.is_empty() {
            anyhow::bail!("USB hub must be specified when power control is enabled");
        }
        if config.power.usb_port == 0 {
            anyhow::bail!("USB port must be specified when power control is enabled");
        }
    }

    // Validate consistency threshold
    if config.recovery.consistency_threshold < 0.0 || config.recovery.consistency_threshold > 1.0 {
        anyhow::bail!("consistency_threshold must be between 0.0 and 1.0");
    }

    // Validate passes
    if config.passes.is_empty() {
        tracing::warn!("No passes configured. Using default passes.");
    }

    for (i, pass) in config.passes.iter().enumerate() {
        if pass.batch_sectors == 0 {
            anyhow::bail!("Pass {} ({}) has batch_sectors = 0", i + 1, pass.name);
        }
    }

    Ok(())
}
