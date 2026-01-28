# Disk Rescue - Project Plan

**Version:** 1.0  
**Date:** 2025-01-28  
**Author:** Sebastian / Claude  
**Repository:** https://git.apps.pcbastler.de/things/disk-rescue

---

## 1. Project Overview

```
┌─────────────────────────────────────────────────────────────────┐
│                    DISK RESCUE                                   │
├─────────────────────────────────────────────────────────────────┤
│                                                                  │
│  Purpose:    Sector-based data recovery from failing storage    │
│              devices (NVMe, SSD, HDD) with USB power-cycling    │
│                                                                  │
│  Language:   Rust                                                │
│                                                                  │
│  Key Features:                                                   │
│  - Multi-pass recovery with decreasing batch sizes              │
│  - USB power-cycling for stuck controllers                      │
│  - Comprehensive forensic logging                               │
│  - HTML report with sector heatmap visualization                │
│  - Configurable read modes (Direct I/O vs Buffered)            │
│  - Chunk-based storage with full traceability                   │
│  - Support for NVMe, SATA SSD, and HDD                         │
│                                                                  │
│  Target Use Case:                                                │
│  NVMe SSD with failing controller                    │
│  (but designed to work with any block device)                   │
│                                                                  │
└─────────────────────────────────────────────────────────────────┘
```

---

## 2. Architecture

```
┌─────────────────────────────────────────────────────────────────┐
│                    MODULE ARCHITECTURE                           │
├─────────────────────────────────────────────────────────────────┤
│                                                                  │
│  ┌─────────────────────────────────────────────────────────┐    │
│  │                        CLI                               │    │
│  │                   (clap + config)                        │    │
│  └─────────────────────────┬───────────────────────────────┘    │
│                            │                                     │
│                            ▼                                     │
│  ┌─────────────────────────────────────────────────────────┐    │
│  │                    Orchestrator                          │    │
│  │            (Main control, pass management)               │    │
│  └───┬─────────┬─────────┬─────────┬───────────────────────┘    │
│      │         │         │         │                             │
│      ▼         ▼         ▼         ▼                             │
│  ┌───────┐ ┌───────┐ ┌───────┐ ┌───────┐  ┌───────────────┐     │
│  │ Power │ │Reader │ │ Chunk │ │Logger │  │    Report     │     │
│  │Control│ │       │ │Manager│ │       │  │   Generator   │     │
│  └───┬───┘ └───┬───┘ └───┬───┘ └───┬───┘  └───────┬───────┘     │
│      │         │         │         │              │              │
│      ▼         ▼         ▼         ▼              ▼              │
│  ┌───────┐ ┌───────┐ ┌───────┐ ┌───────┐  ┌───────────────┐     │
│  │uhubctl│ │/dev/  │ │chunks/│ │ logs/ │  │  report.html  │     │
│  │       │ │ sdX   │ │       │ │.jsonl │  │  + heatmap    │     │
│  └───────┘ └───────┘ └───────┘ └───────┘  └───────────────┘     │
│                                                                  │
└─────────────────────────────────────────────────────────────────┘
```

---

## 3. Project Structure

```
disk-rescue/
├── Cargo.toml
├── Cargo.lock
├── README.md
├── PLAN.md                      # This document
├── LICENSE
├── config.example.toml          # Example configuration
│
├── src/
│   ├── main.rs                  # Entry point, CLI parsing
│   ├── lib.rs                   # Library root, re-exports
│   │
│   ├── config/
│   │   ├── mod.rs
│   │   ├── types.rs             # Config structs
│   │   ├── loader.rs            # TOML loading & validation
│   │   └── defaults.rs          # Default values
│   │
│   ├── device/
│   │   ├── mod.rs
│   │   ├── info.rs              # Device detection & info
│   │   ├── reader.rs            # Low-level sector reading
│   │   └── read_mode.rs         # Direct I/O vs Buffered
│   │
│   ├── power/
│   │   ├── mod.rs
│   │   ├── uhubctl.rs           # uhubctl integration
│   │   ├── controller.rs        # Power control logic
│   │   └── timing.rs            # Optimal timing strategies
│   │
│   ├── chunk/
│   │   ├── mod.rs
│   │   ├── manager.rs           # Chunk lifecycle management
│   │   ├── metadata.rs          # Chunk metadata structures
│   │   ├── writer.rs            # Chunk file writing
│   │   └── finalizer.rs         # Merge chunks to image
│   │
│   ├── recovery/
│   │   ├── mod.rs
│   │   ├── orchestrator.rs      # Main recovery logic
│   │   ├── pass.rs              # Pass execution
│   │   ├── consistency.rs       # Multi-read verification
│   │   └── state.rs             # Recovery state persistence
│   │
│   ├── logging/
│   │   ├── mod.rs
│   │   ├── forensic.rs          # Detailed forensic logging
│   │   ├── events.rs            # Event types for logging
│   │   └── writer.rs            # Log file management
│   │
│   ├── report/
│   │   ├── mod.rs
│   │   ├── generator.rs         # HTML report generation
│   │   ├── heatmap.rs           # Sector heatmap visualization
│   │   ├── statistics.rs        # Recovery statistics
│   │   └── templates.rs         # HTML templates
│   │
│   ├── progress/
│   │   ├── mod.rs
│   │   └── display.rs           # Terminal progress display
│   │
│   └── util/
│       ├── mod.rs
│       ├── checksum.rs          # SHA256, CRC32
│       ├── time.rs              # Duration formatting
│       └── units.rs             # Size formatting (bytes, sectors)
│
├── templates/
│   ├── report.html.hbs          # Handlebars template for report
│   └── heatmap.svg.hbs          # SVG heatmap template
│
└── tests/
    ├── integration/
    │   ├── mock_device.rs       # Simulated failing device
    │   └── recovery_test.rs
    └── unit/
        ├── chunk_test.rs
        └── reader_test.rs
```

---

## 4. Data Structures

### 4.1 Configuration

```rust
/// Main configuration structure
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub device: DeviceConfig,
    pub output: OutputConfig,
    pub power: PowerConfig,
    pub timing: TimingConfig,
    pub recovery: RecoveryConfig,
    pub logging: LoggingConfig,
    pub passes: Vec<PassConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceConfig {
    /// Path to block device (e.g., /dev/sdb)
    pub path: PathBuf,
    
    /// Logical sector size (typically 512 or 4096)
    /// Auto-detected if not specified
    pub sector_size: Option<u32>,
    
    /// Total sectors (auto-detected if not specified)
    pub total_sectors: Option<u64>,
    
    /// Device type hint (auto-detected if not specified)
    pub device_type: Option<DeviceType>,
    
    /// Read mode selection
    pub read_mode: ReadMode,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum DeviceType {
    NVMe,
    SataSSD,
    SataHDD,
    USB,
    Unknown,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum ReadMode {
    /// O_DIRECT - bypass kernel cache (recommended for recovery)
    Direct,
    
    /// Normal buffered I/O through kernel cache
    Buffered,
    
    /// O_DIRECT + O_SYNC - most paranoid mode
    DirectSync,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OutputConfig {
    /// Output directory for chunks, logs, reports
    pub directory: PathBuf,
    
    /// Sectors per chunk (default: 200_000)
    pub sectors_per_chunk: u64,
    
    /// Fill value for unreadable sectors (default: 0x00)
    pub bad_sector_fill: u8,
    
    /// Generate sparse file for final image
    pub sparse_output: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PowerConfig {
    /// Enable USB power cycling
    pub enabled: bool,
    
    /// USB hub location for uhubctl (e.g., "2-1")
    pub usb_hub: String,
    
    /// USB port number
    pub usb_port: u8,
    
    /// Power off duration in milliseconds
    pub power_off_ms: u64,
    
    /// Additional wait after power on
    pub power_on_wait_ms: u64,
    
    /// Maximum time to wait for device to appear
    pub device_timeout_ms: u64,
    
    /// Minimum time between power cycles (prevent rapid cycling)
    pub min_cycle_interval_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TimingConfig {
    /// Read timeout per operation in milliseconds
    pub read_timeout_ms: u64,
    
    /// Timeout for entire batch in milliseconds
    pub batch_timeout_ms: u64,
    
    /// Delay between read retries
    pub retry_delay_ms: u64,
    
    /// Settle time after device appears
    pub device_settle_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryConfig {
    /// Maximum retries per chunk across all passes
    pub max_chunk_retries: u8,
    
    /// Maximum retries per sector in final pass
    pub max_sector_retries: u8,
    
    /// Number of reads for consistency verification
    pub consistency_reads: u8,
    
    /// Minimum confidence threshold (0.0 - 1.0)
    pub consistency_threshold: f32,
    
    /// Save all read variants for uncertain sectors
    pub save_variants: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PassConfig {
    /// Pass name for display and logging
    pub name: String,
    
    /// Sectors to read in one batch
    pub batch_sectors: u64,
    
    /// Maximum retries per batch in this pass
    pub max_retries: u8,
    
    /// Trigger power cycle on error
    pub power_cycle_on_error: bool,
    
    /// Skip chunks already marked complete
    pub skip_completed: bool,
    
    /// Only process chunks with specific status
    pub target_status: Option<Vec<ChunkStatus>>,
    
    /// Enable multi-read consistency check (for final pass)
    pub consistency_check: bool,
    
    /// Read direction (Forward, Reverse, Alternating)
    pub direction: ReadDirection,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum ReadDirection {
    Forward,
    Reverse,
    Alternating,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoggingConfig {
    /// Console log level
    pub console_level: LogLevel,
    
    /// File log level
    pub file_level: LogLevel,
    
    /// Enable forensic logging (detailed event log)
    pub forensic: bool,
    
    /// Forensic log format
    pub forensic_format: ForensicFormat,
    
    /// Log rotation size in MB (0 = no rotation)
    pub rotate_size_mb: u64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub enum ForensicFormat {
    /// One JSON object per line
    JsonLines,
    
    /// Structured binary format (more compact)
    Binary,
}
```

### 4.2 Chunk Management

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChunkStatus {
    /// Not yet attempted
    Pending,
    
    /// Currently being processed
    InProgress,
    
    /// All sectors read successfully
    Complete,
    
    /// Some sectors failed, some succeeded
    Partial,
    
    /// All attempts exhausted, some sectors unrecoverable
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkMeta {
    /// Unique chunk identifier (sequential)
    pub chunk_id: u32,
    
    /// First sector in this chunk (inclusive)
    pub start_sector: u64,
    
    /// Last sector in this chunk (inclusive)
    pub end_sector: u64,
    
    /// Current status
    pub status: ChunkStatus,
    
    /// Total read attempts across all passes
    pub total_attempts: u16,
    
    /// Successfully read sectors
    pub sectors_ok: u64,
    
    /// List of sectors that failed to read
    pub sectors_failed: Vec<u64>,
    
    /// List of sectors with low confidence (need verification)
    pub sectors_uncertain: Vec<UncertainSector>,
    
    /// SHA256 checksum of chunk data (if complete)
    pub checksum: Option<[u8; 32]>,
    
    /// Timestamps
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub completed_at: Option<DateTime<Utc>>,
    
    /// Timing statistics
    pub read_times_ms: Vec<u64>,
    pub power_cycles: u16,
    
    /// Which pass completed this chunk
    pub completed_in_pass: Option<u8>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UncertainSector {
    pub sector: u64,
    pub confidence: f32,
    pub variants_saved: u8,
    pub chosen_variant: Option<u8>,
}
```

### 4.3 Recovery State

```rust
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryState {
    /// State format version
    pub version: u8,
    
    /// Unique session identifier
    pub session_id: Uuid,
    
    /// Device information (captured at start)
    pub device_info: DeviceInfo,
    
    /// Configuration snapshot
    pub config_snapshot: Config,
    
    /// Chunk configuration
    pub total_sectors: u64,
    pub sector_size: u32,
    pub sectors_per_chunk: u64,
    pub total_chunks: u32,
    
    /// Current progress
    pub current_pass: u8,
    pub current_chunk: Option<u32>,
    
    /// Timestamps
    pub started_at: DateTime<Utc>,
    pub last_activity: DateTime<Utc>,
    
    /// Statistics
    pub stats: RecoveryStats,
    
    /// Chunk metadata (stored separately, referenced here)
    /// In practice, loaded on-demand to save memory
    pub chunks_loaded: bool,
}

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
    pub rotation_rate: Option<u32>,  // 0 = SSD, >0 = HDD RPM
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RecoveryStats {
    pub chunks_complete: u32,
    pub chunks_partial: u32,
    pub chunks_failed: u32,
    pub chunks_pending: u32,
    
    pub sectors_total: u64,
    pub sectors_read_ok: u64,
    pub sectors_read_failed: u64,
    pub sectors_uncertain: u64,
    
    pub bytes_read: u64,
    pub bytes_written: u64,
    
    pub power_cycles: u32,
    pub read_errors: u64,
    pub timeouts: u64,
    pub device_disconnects: u32,
    
    pub total_read_time_ms: u64,
    pub total_elapsed_ms: u64,
}
```

### 4.4 Forensic Logging Events

```rust
/// All events are logged with timestamp and can be replayed for analysis
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum ForensicEvent {
    // Session events
    SessionStart {
        session_id: Uuid,
        config: Config,
        device_info: DeviceInfo,
    },
    SessionEnd {
        session_id: Uuid,
        stats: RecoveryStats,
        outcome: SessionOutcome,
    },
    
    // Pass events
    PassStart {
        pass_number: u8,
        pass_config: PassConfig,
        chunks_to_process: u32,
    },
    PassEnd {
        pass_number: u8,
        stats: PassStats,
    },
    
    // Chunk events
    ChunkStart {
        chunk_id: u32,
        start_sector: u64,
        end_sector: u64,
    },
    ChunkComplete {
        chunk_id: u32,
        status: ChunkStatus,
        checksum: Option<[u8; 32]>,
        duration_ms: u64,
    },
    
    // Read events (most granular)
    ReadAttempt {
        sector_start: u64,
        sector_count: u64,
        attempt: u8,
    },
    ReadSuccess {
        sector_start: u64,
        sector_count: u64,
        duration_ms: u64,
        bytes_read: u64,
    },
    ReadFailure {
        sector_start: u64,
        sector_count: u64,
        error: ReadError,
        duration_ms: u64,
    },
    ReadTimeout {
        sector_start: u64,
        sector_count: u64,
        timeout_ms: u64,
    },
    
    // Sector-level events
    SectorOk {
        sector: u64,
        checksum_crc32: u32,
    },
    SectorFailed {
        sector: u64,
        attempts: u8,
        last_error: ReadError,
    },
    SectorUncertain {
        sector: u64,
        confidence: f32,
        variants: Vec<VariantInfo>,
    },
    SectorFilledZero {
        sector: u64,
        reason: String,
    },
    
    // Power events
    PowerCycleStart {
        reason: PowerCycleReason,
    },
    PowerOff {
        hub: String,
        port: u8,
    },
    PowerOn {
        hub: String,
        port: u8,
    },
    PowerCycleComplete {
        duration_ms: u64,
        device_returned: bool,
    },
    
    // Device events
    DeviceAppeared {
        path: PathBuf,
        settle_ms: u64,
    },
    DeviceLost {
        path: PathBuf,
        during_operation: bool,
    },
    DeviceError {
        error: String,
    },
    
    // Consistency check events
    ConsistencyCheck {
        sector: u64,
        reads: u8,
        matching: u8,
        confidence: f32,
    },
    
    // State events
    StateSaved {
        chunks_updated: u32,
    },
    StateLoaded {
        session_id: Uuid,
        resuming_from_pass: u8,
        resuming_from_chunk: Option<u32>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VariantInfo {
    pub variant_id: u8,
    pub checksum_crc32: u32,
    pub occurrences: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum ReadError {
    Timeout,
    IoError(String),
    DeviceLost,
    InvalidData,
    PermissionDenied,
    DeviceBusy,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum PowerCycleReason {
    ReadTimeout,
    ReadError,
    DeviceLost,
    ScheduledReset,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum SessionOutcome {
    Complete,
    PartialSuccess,
    Aborted,
    Error(String),
}
```

---

## 5. Read Mode Implementation

```rust
/// Configurable read modes for different scenarios
impl SectorReader {
    pub fn open(path: &Path, mode: ReadMode) -> Result<Self> {
        let flags = match mode {
            ReadMode::Direct => {
                // Bypass kernel buffer cache
                // - Prevents reading stale cached data
                // - Ensures we see actual device behavior
                // - Requires aligned buffers (sector_size alignment)
                libc::O_RDONLY | libc::O_DIRECT
            }
            ReadMode::Buffered => {
                // Use kernel buffer cache
                // - May be faster for working devices
                // - Risk of reading cached data after errors
                libc::O_RDONLY
            }
            ReadMode::DirectSync => {
                // Most paranoid mode
                // - O_DIRECT: bypass cache
                // - O_SYNC: wait for hardware confirmation
                libc::O_RDONLY | libc::O_DIRECT | libc::O_SYNC
            }
        };
        
        // ... open with flags
    }
}
```

**When to use which mode:**

| Mode | Use Case | Pros | Cons |
|------|----------|------|------|
| `Direct` | **Default for recovery** | Accurate error detection, no stale cache | Requires aligned buffers |
| `Buffered` | Quick scan of healthy areas | Faster, simpler | May miss errors |
| `DirectSync` | Critical forensic work | Maximum reliability | Slowest |

---

## 6. Power Cycling Optimization

```
┌─────────────────────────────────────────────────────────────────┐
│                 OPTIMAL POWER CYCLE TIMING                       │
├─────────────────────────────────────────────────────────────────┤
│                                                                  │
│  Phase 1: Power Off                                              │
│  ─────────────────                                               │
│  └─ Immediate via uhubctl                                        │
│                                                                  │
│  Phase 2: Discharge Wait                                         │
│  ────────────────────────                                        │
│  └─ Wait for capacitors to discharge                            │
│  └─ Default: 2000ms                                             │
│  └─ NVMe may need longer (3000ms) due to larger caps            │
│  └─ HDD may need shorter (1000ms)                               │
│                                                                  │
│  Phase 3: Power On                                               │
│  ────────────────                                                │
│  └─ Via uhubctl                                                 │
│                                                                  │
│  Phase 4: Device Enumeration Wait                                │
│  ─────────────────────────────────                              │
│  └─ USB enumeration: ~500ms                                     │
│  └─ Device initialization: ~1000-5000ms (device dependent)      │
│  └─ Poll for /dev/sdX appearance                                │
│                                                                  │
│  Phase 5: Settle Time                                            │
│  ────────────────────                                            │
│  └─ Additional wait after device appears                        │
│  └─ Default: 1000ms                                             │
│  └─ Allows firmware to fully initialize                         │
│                                                                  │
│  Total Cycle Time: ~4-10 seconds                                 │
│                                                                  │
│  Adaptive Timing:                                                │
│  ─────────────────                                               │
│  - Track successful vs failed reads after power cycle           │
│  - Increase settle time if reads fail immediately after cycle   │
│  - Decrease times if device is consistently stable              │
│                                                                  │
└─────────────────────────────────────────────────────────────────┘
```

```rust
pub struct PowerController {
    config: PowerConfig,
    
    // Adaptive timing
    last_cycle: Option<Instant>,
    successful_reads_after_cycle: u32,
    failed_reads_after_cycle: u32,
    
    // Current adjusted timings
    current_off_duration: Duration,
    current_settle_duration: Duration,
}

impl PowerController {
    /// Perform optimized power cycle
    pub async fn cycle(&mut self) -> Result<PowerCycleResult> {
        // Enforce minimum interval between cycles
        if let Some(last) = self.last_cycle {
            let since_last = last.elapsed();
            let min_interval = Duration::from_millis(self.config.min_cycle_interval_ms);
            if since_last < min_interval {
                tokio::time::sleep(min_interval - since_last).await;
            }
        }
        
        let start = Instant::now();
        
        // Phase 1: Power Off
        self.uhubctl_power_off()?;
        
        // Phase 2: Discharge Wait (adaptive)
        tokio::time::sleep(self.current_off_duration).await;
        
        // Phase 3: Power On
        self.uhubctl_power_on()?;
        
        // Phase 4: Wait for device
        let device_appeared = self.wait_for_device().await?;
        
        // Phase 5: Settle time (adaptive)
        tokio::time::sleep(self.current_settle_duration).await;
        
        self.last_cycle = Some(Instant::now());
        
        Ok(PowerCycleResult {
            duration: start.elapsed(),
            device_returned: device_appeared,
        })
    }
    
    /// Adjust timing based on success/failure patterns
    pub fn report_read_result(&mut self, success: bool) {
        if success {
            self.successful_reads_after_cycle += 1;
        } else {
            self.failed_reads_after_cycle += 1;
            
            // If reads fail immediately after cycle, increase settle time
            if self.successful_reads_after_cycle == 0 {
                self.current_settle_duration = 
                    (self.current_settle_duration * 3 / 2)
                    .min(Duration::from_secs(10));
            }
        }
    }
}
```

---

## 7. HTML Report with Heatmap

```
┌─────────────────────────────────────────────────────────────────┐
│                    HTML REPORT STRUCTURE                         │
├─────────────────────────────────────────────────────────────────┤
│                                                                  │
│  report.html                                                     │
│  ├── Header                                                      │
│  │   ├── Session ID, Date, Duration                             │
│  │   └── Device Info (Model, Serial, Size)                      │
│  │                                                               │
│  ├── Summary Statistics                                          │
│  │   ├── Total/Read/Failed Sectors                              │
│  │   ├── Recovery Percentage                                    │
│  │   ├── Power Cycles                                           │
│  │   └── Time Statistics                                        │
│  │                                                               │
│  ├── Sector Heatmap (SVG)                                       │
│  │   ├── Visual grid of all sectors                             │
│  │   ├── Color coding:                                          │
│  │   │   ├── Green: OK (first attempt)                         │
│  │   │   ├── Yellow: OK (multiple attempts)                    │
│  │   │   ├── Orange: Uncertain (low confidence)                │
│  │   │   ├── Red: Failed                                       │
│  │   │   └── Gray: Not yet attempted                           │
│  │   └── Interactive: hover for sector details                  │
│  │                                                               │
│  ├── Pass-by-Pass Breakdown                                     │
│  │   ├── Pass 1 statistics                                      │
│  │   ├── Pass 2 statistics                                      │
│  │   └── ...                                                    │
│  │                                                               │
│  ├── Failed Sectors List                                        │
│  │   ├── Sector number                                          │
│  │   ├── Attempts                                               │
│  │   ├── Last error                                             │
│  │   └── Position in file                                       │
│  │                                                               │
│  ├── Uncertain Sectors List                                     │
│  │   ├── Sector number                                          │
│  │   ├── Confidence score                                       │
│  │   ├── Variants saved                                         │
│  │   └── Chosen variant                                         │
│  │                                                               │
│  ├── Timeline                                                    │
│  │   ├── Power cycle events                                     │
│  │   ├── Error spikes                                           │
│  │   └── Progress over time                                     │
│  │                                                               │
│  └── Configuration Dump                                          │
│      └── Full config used for this recovery                     │
│                                                                  │
└─────────────────────────────────────────────────────────────────┘
```

### Heatmap Implementation

```rust
pub struct HeatmapGenerator {
    width_sectors: u64,   // Sectors per row
    height_rows: u64,     // Number of rows
    cell_size_px: u32,    // Pixel size per cell
}

#[derive(Debug, Clone, Copy)]
pub enum SectorStatus {
    Pending,
    OkFirstAttempt,
    OkRetried { attempts: u8 },
    Uncertain { confidence: f32 },
    Failed,
    FilledZero,
}

impl HeatmapGenerator {
    pub fn generate_svg(&self, sectors: &[SectorStatus]) -> String {
        // Generate SVG with colored rectangles
        // Each cell represents a sector or group of sectors
        // Include hover tooltips with sector info
    }
    
    fn status_to_color(status: SectorStatus) -> &'static str {
        match status {
            SectorStatus::Pending => "#808080",           // Gray
            SectorStatus::OkFirstAttempt => "#4CAF50",    // Green
            SectorStatus::OkRetried { attempts } => {
                // Gradient from green to yellow based on attempts
                match attempts {
                    1 => "#4CAF50",   // Green
                    2 => "#8BC34A",   // Light green
                    3 => "#CDDC39",   // Lime
                    4 => "#FFEB3B",   // Yellow
                    _ => "#FFC107",   // Amber
                }
            }
            SectorStatus::Uncertain { confidence } => {
                // Gradient from orange to red based on confidence
                if confidence > 0.7 {
                    "#FF9800"  // Orange
                } else if confidence > 0.5 {
                    "#FF5722"  // Deep orange
                } else {
                    "#F44336"  // Red
                }
            }
            SectorStatus::Failed => "#B71C1C",            // Dark red
            SectorStatus::FilledZero => "#9C27B0",        // Purple
        }
    }
}
```

---

## 8. Output Directory Structure

```
{output_dir}/
├── state.json                    # Recovery state (for resume)
├── config.toml                   # Config snapshot
│
├── chunks/                       # Chunk data files
│   ├── 000000_00000000000-00000199999.bin
│   ├── 000001_00000200000-00000399999.bin
│   ├── ...
│   └── 019535_03906800000-03907029167.bin
│
├── meta/                         # Chunk metadata
│   ├── 000000.json
│   ├── 000001.json
│   └── ...
│
├── variants/                     # Uncertain sector variants
│   └── sector_12345678/
│       ├── variant_0.bin
│       ├── variant_1.bin
│       └── info.json
│
├── logs/                         # Log files
│   ├── recovery.log              # Human-readable log
│   ├── forensic.jsonl            # Forensic event log
│   └── errors.log                # Errors only
│
├── reports/                      # Generated reports
│   ├── report_20250128_143022.html
│   ├── heatmap_20250128_143022.svg
│   └── summary_20250128_143022.json
│
├── bad_sectors.txt               # List of unreadable sectors
├── uncertain_sectors.txt         # List of uncertain sectors
│
└── final/                        # Finalized output
    ├── image.raw                 # Complete disk image
    ├── image.raw.sha256          # Checksum
    └── bad_sector_map.bin        # Binary map of bad sectors
```

---

## 9. CLI Interface

```
disk-rescue 0.1.0
Sector-based recovery tool for failing storage devices

USAGE:
    disk-rescue [OPTIONS] <COMMAND>

COMMANDS:
    init        Initialize new recovery session
    run         Start or resume recovery
    status      Show current progress and statistics
    verify      Verify chunk integrity
    finalize    Merge chunks into final image
    report      Generate HTML report
    info        Show device information
    help        Print help information

OPTIONS:
    -c, --config <FILE>     Configuration file [default: config.toml]
    -v, --verbose           Increase verbosity (-v, -vv, -vvv)
    -q, --quiet             Suppress non-error output
        --log-file <FILE>   Write logs to file
        --no-color          Disable colored output
    -h, --help              Print help
    -V, --version           Print version

───────────────────────────────────────────────────────────────────

SUBCOMMAND: init

    Initialize a new recovery session

USAGE:
    disk-rescue init [OPTIONS] --device <PATH> --output <DIR>

OPTIONS:
    -d, --device <PATH>           Block device path [required]
    -o, --output <DIR>            Output directory [required]
        --sector-size <SIZE>      Sector size [default: auto-detect]
        --sectors-per-chunk <N>   Sectors per chunk [default: 200000]
        --read-mode <MODE>        Read mode: direct, buffered, direct-sync
                                  [default: direct]
        --usb-hub <HUB>           USB hub for power control
        --usb-port <PORT>         USB port number
        --no-power-control        Disable USB power cycling

───────────────────────────────────────────────────────────────────

SUBCOMMAND: run

    Start or resume recovery process

USAGE:
    disk-rescue run [OPTIONS]

OPTIONS:
        --pass <N>              Run specific pass only (1-4)
        --chunk <ID>            Process specific chunk only
        --from-chunk <ID>       Start from chunk ID
        --to-chunk <ID>         Stop at chunk ID
        --reverse               Process chunks in reverse order
        --dry-run               Simulate without actual reads
        --no-power-cycle        Disable power cycling (for testing)
        --continue-on-error     Don't stop on fatal errors

───────────────────────────────────────────────────────────────────

SUBCOMMAND: finalize

    Merge chunks into final disk image

USAGE:
    disk-rescue finalize [OPTIONS]

OPTIONS:
    -o, --output <FILE>         Output image path [default: image.raw]
        --fill-byte <BYTE>      Fill byte for bad sectors [default: 0x00]
        --sparse                Create sparse file
        --verify                Verify chunks before merging
        --keep-chunks           Don't delete chunks after merge

───────────────────────────────────────────────────────────────────

SUBCOMMAND: report

    Generate HTML report with heatmap

USAGE:
    disk-rescue report [OPTIONS]

OPTIONS:
    -o, --output <FILE>         Output HTML file
        --format <FMT>          Format: html, json, text [default: html]
        --include-timeline      Include event timeline
        --heatmap-resolution    Heatmap resolution [default: auto]
```

---

## 10. Example Configuration File

```toml
# config.toml - Disk Rescue Configuration
# 
# This is an example configuration for recovering a NVMe SSD
# with a failing controller via USB enclosure.

[device]
path = "/dev/sdb"
# sector_size = 512           # Auto-detected
# total_sectors = 3907029168  # Auto-detected
read_mode = "direct"          # direct | buffered | direct-sync

[output]
directory = "/mnt/recovery/nvme-rescue"
sectors_per_chunk = 200_000   # ~97 MB per chunk
# sectors_per_chunk = 10_000  # ~4.8 MB per chunk (for debugging)
bad_sector_fill = 0x00
sparse_output = false

[power]
enabled = true
usb_hub = "2-1"
usb_port = 2
power_off_ms = 2000           # Discharge time
power_on_wait_ms = 1000       # Post-power-on settle
device_timeout_ms = 30000     # Max wait for device
min_cycle_interval_ms = 5000  # Prevent rapid cycling

[timing]
read_timeout_ms = 10000       # Per-read timeout
batch_timeout_ms = 60000      # Per-batch timeout
retry_delay_ms = 100          # Delay between retries
device_settle_ms = 1000       # Settle after device appears

[recovery]
max_chunk_retries = 5
max_sector_retries = 10
consistency_reads = 3
consistency_threshold = 0.66  # 2/3 must match
save_variants = true

[logging]
console_level = "info"
file_level = "debug"
forensic = true
forensic_format = "json_lines"
rotate_size_mb = 100

# Pass 1: Fast scan with large batches
[[passes]]
name = "Fast Scan"
batch_sectors = 10_000
max_retries = 1
power_cycle_on_error = true
skip_completed = true
consistency_check = false
direction = "forward"

# Pass 2: Medium batches for partial chunks
[[passes]]
name = "Medium Retry"
batch_sectors = 1_000
max_retries = 3
power_cycle_on_error = true
skip_completed = true
target_status = ["partial", "failed"]
consistency_check = false
direction = "forward"

# Pass 3: Small batches
[[passes]]
name = "Fine Recovery"
batch_sectors = 100
max_retries = 5
power_cycle_on_error = true
skip_completed = true
target_status = ["partial", "failed"]
consistency_check = false
direction = "reverse"

# Pass 4: Sector-by-sector with consistency check
[[passes]]
name = "Sector-by-Sector"
batch_sectors = 1
max_retries = 10
power_cycle_on_error = true
skip_completed = true
target_status = ["partial", "failed"]
consistency_check = true
direction = "alternating"
```

---

## 11. Dependencies (Cargo.toml)

```toml
[package]
name = "disk-rescue"
version = "0.1.0"
edition = "2021"
authors = ["Sebastian"]
description = "Sector-based recovery tool for failing storage devices"
license = "LicenseRef-Proprietary"
repository = "https://git.apps.pcbastler.de/things/disk-rescue"

[dependencies]
# CLI
clap = { version = "4", features = ["derive", "env"] }

# Async runtime
tokio = { version = "1", features = ["full"] }

# Serialization
serde = { version = "1", features = ["derive"] }
serde_json = "1"
toml = "0.8"

# Time handling
chrono = { version = "0.4", features = ["serde"] }

# Logging
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["env-filter", "json"] }
tracing-appender = "0.2"

# Error handling
anyhow = "1"
thiserror = "1"

# Low-level I/O
nix = { version = "0.28", features = ["fs", "ioctl"] }
libc = "0.2"

# Async file I/O
tokio-uring = { version = "0.4", optional = true }

# Progress display
indicatif = "0.17"
console = "0.15"

# Checksums
sha2 = "0.10"
crc32fast = "1"

# UUID
uuid = { version = "1", features = ["v4", "serde"] }

# HTML templating
handlebars = "5"

# Byte formatting
bytesize = "1"

# Human-readable durations
humantime = "2"

[dev-dependencies]
tempfile = "3"
assert_cmd = "2"
predicates = "3"

[features]
default = []
io-uring = ["tokio-uring"]  # Optional io_uring support

[profile.release]
lto = true
codegen-units = 1
opt-level = 3
```

---

## 12. Implementation Order

```
Phase 1: Foundation
═══════════════════
□ Project setup (Cargo.toml, structure)
□ Config loading and validation
□ Basic CLI framework
□ Logging infrastructure
□ Device info detection

Phase 2: Core I/O
═════════════════
□ Sector reader with read modes
□ Timeout handling
□ Device error detection
□ Power controller (uhubctl wrapper)

Phase 3: Chunk Management
═════════════════════════
□ Chunk metadata structures
□ Chunk file writer
□ State persistence
□ Resume functionality

Phase 4: Recovery Logic
═══════════════════════
□ Orchestrator
□ Multi-pass logic
□ Batch processing
□ Consistency checker

Phase 5: Reporting
══════════════════
□ Forensic event logging
□ Statistics collection
□ HTML report generator
□ Heatmap SVG generator

Phase 6: Finalization
═════════════════════
□ Chunk merger
□ Bad sector documentation
□ Final image creation
□ Verification

Phase 7: Polish
═══════════════
□ Error messages
□ Progress display
□ Documentation
□ Tests
```

---

## 13. Open Questions / Decisions Made

| Question | Decision |
|----------|----------|
| Chunk size default | 200,000 sectors (~97 MB), configurable |
| Bad sector fill | 0x00, documented in bad_sectors.txt |
| Forensic log format | JSON Lines for easy parsing |
| Read mode default | Direct I/O (O_DIRECT) |
| Async runtime | Tokio (for timeouts and power cycling) |
| HTML template engine | Handlebars |

---

## 14. Notes

- All timestamps in UTC
- All sector numbers are 0-indexed
- Chunk IDs are sequential starting from 0
- File names include sector ranges for easy identification
- State is saved after each chunk to allow resume
- Power cycling respects minimum interval to prevent hardware damage
- Forensic log can be replayed for post-mortem analysis

---

*Document Version: 1.0*  
*Last Updated: 2025-01-28*
