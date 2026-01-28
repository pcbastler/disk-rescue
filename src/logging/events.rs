//! Forensic event definitions

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::chunk::ChunkStatus;
use crate::config::Config;
use crate::device::DeviceInfo;
use crate::recovery::RecoveryStats;

/// All forensic events
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ForensicEvent {
    // Session events
    SessionStart {
        session_id: Uuid,
        config: Box<Config>,
        device_info: Option<DeviceInfo>,
        timestamp: DateTime<Utc>,
    },
    SessionEnd {
        session_id: Uuid,
        stats: RecoveryStats,
        outcome: SessionOutcome,
        timestamp: DateTime<Utc>,
    },

    // Pass events
    PassStart {
        pass_number: u8,
        pass_name: String,
        chunks_to_process: u32,
        timestamp: DateTime<Utc>,
    },
    PassEnd {
        pass_number: u8,
        chunks_processed: u32,
        timestamp: DateTime<Utc>,
    },

    // Chunk events
    ChunkStart {
        chunk_id: u32,
        start_sector: u64,
        end_sector: u64,
        timestamp: DateTime<Utc>,
    },
    ChunkComplete {
        chunk_id: u32,
        status: ChunkStatus,
        checksum: Option<String>,
        duration_ms: u64,
        timestamp: DateTime<Utc>,
    },

    // Read events
    ReadAttempt {
        sector_start: u64,
        sector_count: u64,
        attempt: u8,
        timestamp: DateTime<Utc>,
    },
    ReadSuccess {
        sector_start: u64,
        sector_count: u64,
        duration_ms: u64,
        bytes_read: u64,
        timestamp: DateTime<Utc>,
    },
    ReadFailure {
        sector_start: u64,
        sector_count: u64,
        error: String,
        duration_ms: u64,
        timestamp: DateTime<Utc>,
    },
    ReadTimeout {
        sector_start: u64,
        sector_count: u64,
        timeout_ms: u64,
        timestamp: DateTime<Utc>,
    },

    // Sector events
    SectorOk {
        sector: u64,
        checksum_crc32: u32,
        timestamp: DateTime<Utc>,
    },
    SectorFailed {
        sector: u64,
        attempts: u8,
        last_error: String,
        timestamp: DateTime<Utc>,
    },
    SectorFilledZero {
        sector: u64,
        reason: String,
        timestamp: DateTime<Utc>,
    },

    // Power events
    PowerCycleStart {
        reason: String,
        timestamp: DateTime<Utc>,
    },
    PowerOff {
        hub: String,
        port: u8,
        timestamp: DateTime<Utc>,
    },
    PowerOn {
        hub: String,
        port: u8,
        timestamp: DateTime<Utc>,
    },
    PowerCycleComplete {
        duration_ms: u64,
        device_returned: bool,
        timestamp: DateTime<Utc>,
    },

    // Device events
    DeviceAppeared {
        path: String,
        settle_ms: u64,
        timestamp: DateTime<Utc>,
    },
    DeviceLost {
        path: String,
        during_operation: bool,
        timestamp: DateTime<Utc>,
    },

    // Throttle events
    ThrottleAdjusted {
        multiplier: f32,
        reason: String, // "errors" or "recovery"
        timestamp: DateTime<Utc>,
    },
}

/// Session outcome
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOutcome {
    Complete,
    PartialSuccess,
    Aborted,
    Error(String),
}
