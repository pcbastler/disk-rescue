//! CLI helper functions and session management
//!
//! Common utilities for all commands.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};

use crate::config::{Config, load_session_config};
use crate::device::DeviceInfo;
use crate::recovery::RecoveryState;

/// Resolved session context with all commonly needed data
#[derive(Debug)]
pub struct SessionContext {
    /// Session output directory
    pub output_dir: PathBuf,
    /// Session state
    pub state: RecoveryState,
    /// Optional session config (config.toml)
    pub config: Option<Config>,
}

impl SessionContext {
    /// Get the device path from session state
    pub fn device_path(&self) -> Option<&Path> {
        self.state.device_info.as_ref().map(|d| d.path.as_path())
    }

    /// Get the device info from session state
    pub fn device_info(&self) -> Option<&DeviceInfo> {
        self.state.device_info.as_ref()
    }

    /// Get fill byte from config or default
    pub fn fill_byte(&self) -> u8 {
        self.config.as_ref()
            .map(|c| c.output.bad_sector_fill)
            .unwrap_or(0x00)
    }

    /// Get read mode from config or default
    pub fn read_mode(&self) -> crate::config::ReadMode {
        self.config.as_ref()
            .map(|c| c.device.read_mode)
            .unwrap_or(crate::config::ReadMode::Direct)
    }
}

/// Resolve a directory argument to an absolute path
pub fn resolve_directory(directory: Option<PathBuf>) -> Result<PathBuf> {
    match directory {
        Some(dir) => {
            if dir.is_absolute() {
                Ok(dir)
            } else {
                Ok(std::env::current_dir()?.join(dir))
            }
        }
        None => std::env::current_dir().context("Failed to get current directory"),
    }
}

/// Load a session from a directory
///
/// Returns error if directory is not a valid session.
pub fn load_session(directory: Option<PathBuf>) -> Result<SessionContext> {
    let output_dir = resolve_directory(directory)?;

    let state_path = output_dir.join("state.json");
    if !state_path.exists() {
        bail!(
            "Not a recovery session directory: {:?}\n\
             No state.json found. Did you run 'disk-rescue init' first?",
            output_dir
        );
    }

    let state = RecoveryState::load(&state_path)
        .with_context(|| format!("Failed to load state from {:?}", state_path))?;

    let config = load_session_config(&output_dir)?;

    Ok(SessionContext {
        output_dir,
        state,
        config,
    })
}

/// Try to load a session, returns None if not a session directory
pub fn try_load_session(directory: Option<PathBuf>) -> Result<Option<SessionContext>> {
    let output_dir = resolve_directory(directory)?;

    let state_path = output_dir.join("state.json");
    if !state_path.exists() {
        return Ok(None);
    }

    let state = RecoveryState::load(&state_path)
        .with_context(|| format!("Failed to load state from {:?}", state_path))?;

    let config = load_session_config(&output_dir)?;

    Ok(Some(SessionContext {
        output_dir,
        state,
        config,
    }))
}

/// Resolve device path from explicit argument or session
///
/// Priority:
/// 1. Explicit --device argument
/// 2. Device from session state.json
/// 3. Error
pub fn resolve_device(
    device: Option<PathBuf>,
    directory: Option<PathBuf>,
) -> Result<PathBuf> {
    if let Some(dev) = device {
        return Ok(dev);
    }

    // Try to get from session
    let output_dir = resolve_directory(directory)?;
    let state_path = output_dir.join("state.json");

    if state_path.exists() {
        let state = RecoveryState::load(&state_path)
            .context("Failed to load session state")?;

        state.device_info
            .map(|d| d.path)
            .ok_or_else(|| anyhow::anyhow!(
                "No device info in session. Use --device to specify device path."
            ))
    } else {
        bail!(
            "No --device specified and not in a session directory.\n\
             Use --device /path/to/device or run from a session directory."
        );
    }
}

/// Parse a hex string like "0x00" or "0xFF" into a u8
pub fn parse_fill_byte(s: &str) -> Result<u8> {
    let s = s.trim().to_lowercase();
    if let Some(hex) = s.strip_prefix("0x") {
        u8::from_str_radix(hex, 16).context("Invalid hex fill byte")
    } else {
        s.parse::<u8>().context("Invalid fill byte")
    }
}

/// Get fill byte from CLI argument, session config, or default
pub fn get_fill_byte(cli_arg: Option<&str>, session: Option<&SessionContext>) -> Result<u8> {
    if let Some(fill_str) = cli_arg {
        parse_fill_byte(fill_str)
    } else if let Some(ctx) = session {
        Ok(ctx.fill_byte())
    } else {
        Ok(0x00)
    }
}

/// Parse a size string like "1M", "4K", "1024" into bytes
pub fn parse_size(s: &str) -> Result<usize> {
    let s = s.trim().to_uppercase();
    if let Some(num) = s.strip_suffix("G") {
        let n: usize = num.parse().context("Invalid size")?;
        Ok(n * 1024 * 1024 * 1024)
    } else if let Some(num) = s.strip_suffix("M") {
        let n: usize = num.parse().context("Invalid size")?;
        Ok(n * 1024 * 1024)
    } else if let Some(num) = s.strip_suffix("K") {
        let n: usize = num.parse().context("Invalid size")?;
        Ok(n * 1024)
    } else {
        s.parse::<usize>().context("Invalid size")
    }
}

/// Parse read mode string
pub fn parse_read_mode(s: &str) -> crate::config::ReadMode {
    match s.to_lowercase().as_str() {
        "direct" => crate::config::ReadMode::Direct,
        "buffered" => crate::config::ReadMode::Buffered,
        "direct_sync" => crate::config::ReadMode::DirectSync,
        _ => crate::config::ReadMode::Direct,
    }
}

/// Get read mode from CLI argument, session config, or default
pub fn get_read_mode(cli_arg: Option<&str>, session: Option<&SessionContext>) -> crate::config::ReadMode {
    if let Some(mode_str) = cli_arg {
        parse_read_mode(mode_str)
    } else if let Some(ctx) = session {
        ctx.read_mode()
    } else {
        crate::config::ReadMode::Direct
    }
}
