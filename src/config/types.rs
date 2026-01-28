//! Configuration type definitions

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Main configuration structure
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub device: DeviceConfig,
    pub output: OutputConfig,
    pub power: PowerConfig,
    pub timing: TimingConfig,
    pub recovery: RecoveryConfig,
    pub logging: LoggingConfig,
    #[serde(default)]
    pub passes: Vec<PassConfig>,
}

/// Device configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceConfig {
    /// Path to block device (e.g., /dev/sdb)
    pub path: PathBuf,

    /// Logical sector size (typically 512 or 4096)
    /// Auto-detected if not specified
    #[serde(default)]
    pub sector_size: Option<u32>,

    /// Total sectors (auto-detected if not specified)
    #[serde(default)]
    pub total_sectors: Option<u64>,

    /// Device type hint (auto-detected if not specified)
    #[serde(default)]
    pub device_type: Option<DeviceType>,

    /// Read mode selection
    #[serde(default)]
    pub read_mode: ReadMode,
}

/// Device type enumeration
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DeviceType {
    Nvme,
    SataSsd,
    SataHdd,
    Usb,
    /// Regular file (disk image)
    File,
    Unknown,
}

impl Default for DeviceType {
    fn default() -> Self {
        DeviceType::Unknown
    }
}

/// Read mode for disk access
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadMode {
    /// O_DIRECT - bypass kernel cache (recommended for recovery)
    Direct,

    /// Normal buffered I/O through kernel cache
    Buffered,

    /// O_DIRECT + O_SYNC - most paranoid mode
    DirectSync,
}

impl Default for ReadMode {
    fn default() -> Self {
        ReadMode::Direct
    }
}

/// Output configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputConfig {
    /// Output directory for chunks, logs, reports
    pub directory: PathBuf,

    /// Sectors per chunk (default: 200_000)
    #[serde(default = "default_sectors_per_chunk")]
    pub sectors_per_chunk: u64,

    /// Fill value for unreadable sectors (default: 0x00)
    #[serde(default)]
    pub bad_sector_fill: u8,

    /// Generate sparse file for final image
    #[serde(default)]
    pub sparse_output: bool,

    /// Maximum chunks per subdirectory (default: 1000, 0 = all in one directory)
    #[serde(default = "default_chunks_per_directory")]
    pub chunks_per_directory: u32,
}

fn default_sectors_per_chunk() -> u64 {
    200_000
}

fn default_chunks_per_directory() -> u32 {
    1000
}

/// Power control configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerConfig {
    /// Enable USB power cycling
    #[serde(default = "default_true")]
    pub enabled: bool,

    /// USB hub location for uhubctl (e.g., "2-1")
    #[serde(default)]
    pub usb_hub: String,

    /// USB port number
    #[serde(default)]
    pub usb_port: u8,

    /// Power off duration in milliseconds
    #[serde(default = "default_power_off_ms")]
    pub power_off_ms: u64,

    /// Additional wait after power on
    #[serde(default = "default_power_on_wait_ms")]
    pub power_on_wait_ms: u64,

    /// Maximum time to wait for device to appear
    #[serde(default = "default_device_timeout_ms")]
    pub device_timeout_ms: u64,

    /// Minimum time between power cycles (prevent rapid cycling)
    #[serde(default = "default_min_cycle_interval_ms")]
    pub min_cycle_interval_ms: u64,
}

fn default_true() -> bool {
    true
}

fn default_power_off_ms() -> u64 {
    2000
}

fn default_power_on_wait_ms() -> u64 {
    1000
}

fn default_device_timeout_ms() -> u64 {
    30000
}

fn default_min_cycle_interval_ms() -> u64 {
    5000
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            usb_hub: String::new(),
            usb_port: 0,
            power_off_ms: default_power_off_ms(),
            power_on_wait_ms: default_power_on_wait_ms(),
            device_timeout_ms: default_device_timeout_ms(),
            min_cycle_interval_ms: default_min_cycle_interval_ms(),
        }
    }
}

/// Timing configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimingConfig {
    /// Read timeout per operation in milliseconds
    #[serde(default = "default_read_timeout_ms")]
    pub read_timeout_ms: u64,

    /// Timeout for entire batch in milliseconds
    #[serde(default = "default_batch_timeout_ms")]
    pub batch_timeout_ms: u64,

    /// Delay between read retries
    #[serde(default = "default_retry_delay_ms")]
    pub retry_delay_ms: u64,

    /// Settle time after device appears
    #[serde(default = "default_device_settle_ms")]
    pub device_settle_ms: u64,

    // Throttling configuration

    /// Delay in microseconds after each sector read (0 = disabled)
    #[serde(default)]
    pub sector_delay_us: u64,

    /// Delay in milliseconds after each chunk (0 = disabled)
    #[serde(default)]
    pub chunk_delay_ms: u64,

    /// Maximum read speed in MB/s (0 = unlimited)
    #[serde(default)]
    pub max_read_speed_mbps: u64,

    /// Enable adaptive throttling (automatically slow down on errors)
    #[serde(default)]
    pub adaptive_throttle: bool,
}

fn default_read_timeout_ms() -> u64 {
    10000
}

fn default_batch_timeout_ms() -> u64 {
    60000
}

fn default_retry_delay_ms() -> u64 {
    100
}

fn default_device_settle_ms() -> u64 {
    1000
}

impl Default for TimingConfig {
    fn default() -> Self {
        Self {
            read_timeout_ms: default_read_timeout_ms(),
            batch_timeout_ms: default_batch_timeout_ms(),
            retry_delay_ms: default_retry_delay_ms(),
            device_settle_ms: default_device_settle_ms(),
            sector_delay_us: 0,
            chunk_delay_ms: 0,
            max_read_speed_mbps: 0,
            adaptive_throttle: false,
        }
    }
}

/// Recovery behavior configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryConfig {
    /// Maximum retries per chunk across all passes
    #[serde(default = "default_max_chunk_retries")]
    pub max_chunk_retries: u8,

    /// Maximum retries per sector in final pass
    #[serde(default = "default_max_sector_retries")]
    pub max_sector_retries: u8,

    /// Number of reads for consistency verification
    #[serde(default = "default_consistency_reads")]
    pub consistency_reads: u8,

    /// Minimum confidence threshold (0.0 - 1.0)
    #[serde(default = "default_consistency_threshold")]
    pub consistency_threshold: f32,

    /// Save all read variants for uncertain sectors
    #[serde(default = "default_true")]
    pub save_variants: bool,
}

fn default_max_chunk_retries() -> u8 {
    5
}

fn default_max_sector_retries() -> u8 {
    10
}

fn default_consistency_reads() -> u8 {
    3
}

fn default_consistency_threshold() -> f32 {
    0.66
}

impl Default for RecoveryConfig {
    fn default() -> Self {
        Self {
            max_chunk_retries: default_max_chunk_retries(),
            max_sector_retries: default_max_sector_retries(),
            consistency_reads: default_consistency_reads(),
            consistency_threshold: default_consistency_threshold(),
            save_variants: true,
        }
    }
}

/// Logging configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoggingConfig {
    /// Console log level
    #[serde(default = "default_console_level")]
    pub console_level: LogLevel,

    /// File log level
    #[serde(default = "default_file_level")]
    pub file_level: LogLevel,

    /// Enable forensic logging (detailed event log)
    #[serde(default = "default_true")]
    pub forensic: bool,

    /// Forensic log format
    #[serde(default)]
    pub forensic_format: ForensicFormat,

    /// Log rotation size in MB (0 = no rotation)
    #[serde(default = "default_rotate_size_mb")]
    pub rotate_size_mb: u64,
}

fn default_console_level() -> LogLevel {
    LogLevel::Info
}

fn default_file_level() -> LogLevel {
    LogLevel::Debug
}

fn default_rotate_size_mb() -> u64 {
    100
}

impl Default for LoggingConfig {
    fn default() -> Self {
        Self {
            console_level: default_console_level(),
            file_level: default_file_level(),
            forensic: true,
            forensic_format: ForensicFormat::default(),
            rotate_size_mb: default_rotate_size_mb(),
        }
    }
}

/// Log level
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// Forensic log format
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForensicFormat {
    /// One JSON object per line
    JsonLines,

    /// Structured binary format (more compact)
    Binary,
}

impl Default for ForensicFormat {
    fn default() -> Self {
        ForensicFormat::JsonLines
    }
}

/// Pass configuration
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassConfig {
    /// Pass name for display and logging
    pub name: String,

    /// Sectors to read in one batch
    #[serde(default = "default_batch_sectors")]
    pub batch_sectors: u64,

    /// Maximum retries per batch in this pass
    #[serde(default = "default_pass_max_retries")]
    pub max_retries: u8,

    /// Trigger power cycle on error
    #[serde(default = "default_true")]
    pub power_cycle_on_error: bool,

    /// Skip chunks already marked complete
    #[serde(default = "default_true")]
    pub skip_completed: bool,

    /// Only process chunks with specific status
    #[serde(default)]
    pub target_status: Option<Vec<String>>,

    /// Enable multi-read consistency check (for final pass)
    #[serde(default)]
    pub consistency_check: bool,

    /// Read direction
    #[serde(default)]
    pub direction: ReadDirection,
}

fn default_batch_sectors() -> u64 {
    10_000
}

fn default_pass_max_retries() -> u8 {
    3
}

/// Read direction for passes
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReadDirection {
    Forward,
    Reverse,
    Alternating,
}

impl Default for ReadDirection {
    fn default() -> Self {
        ReadDirection::Forward
    }
}
