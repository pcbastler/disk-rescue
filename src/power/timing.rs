//! Power timing optimization

use std::time::Duration;

/// Optimal timing parameters for different device types
pub struct PowerTiming {
    pub power_off_duration: Duration,
    pub settle_duration: Duration,
    pub device_timeout: Duration,
}

impl PowerTiming {
    /// Default timing for NVMe devices
    pub fn nvme() -> Self {
        Self {
            power_off_duration: Duration::from_millis(3000),
            settle_duration: Duration::from_millis(2000),
            device_timeout: Duration::from_secs(30),
        }
    }

    /// Default timing for SATA SSDs
    pub fn sata_ssd() -> Self {
        Self {
            power_off_duration: Duration::from_millis(2000),
            settle_duration: Duration::from_millis(1500),
            device_timeout: Duration::from_secs(30),
        }
    }

    /// Default timing for HDDs
    pub fn hdd() -> Self {
        Self {
            power_off_duration: Duration::from_millis(1000),
            settle_duration: Duration::from_millis(5000), // HDDs need spinup time
            device_timeout: Duration::from_secs(45),
        }
    }
}
