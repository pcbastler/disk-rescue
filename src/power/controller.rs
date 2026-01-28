//! Power controller implementation
//!
//! Controls USB power cycling via uhubctl for recovering stuck devices.

use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

/// Result of a power cycle operation
#[derive(Debug, Clone)]
pub struct PowerCycleResult {
    /// Total duration of the power cycle
    pub duration: Duration,
    /// Whether the device reappeared after power cycle
    pub device_returned: bool,
    /// Time until device appeared (if it did)
    pub device_appear_time: Option<Duration>,
}

/// Reason for initiating a power cycle
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerCycleReason {
    /// Read operation timed out
    ReadTimeout,
    /// I/O error during read
    ReadError,
    /// Device disappeared
    DeviceLost,
    /// Scheduled reset (e.g., every N chunks)
    Scheduled,
    /// Manual request
    Manual,
}

/// USB power controller using uhubctl
pub struct PowerController {
    /// USB hub location (e.g., "2-1")
    hub: String,
    /// USB port number
    port: u8,
    /// Device path to monitor (e.g., /dev/sdb)
    device_path: Option<PathBuf>,
    /// Duration to keep power off
    power_off_duration: Duration,
    /// Additional settle time after device appears
    settle_duration: Duration,
    /// Maximum time to wait for device to appear
    device_timeout: Duration,
    /// Minimum interval between power cycles
    min_cycle_interval: Duration,
    /// Last power cycle time
    last_cycle: Option<Instant>,
    /// Number of power cycles performed
    cycle_count: u32,
    /// Successful reads after last cycle
    successful_reads_after_cycle: u32,
    /// Failed reads after last cycle
    failed_reads_after_cycle: u32,
}

impl PowerController {
    /// Create a new power controller
    pub fn new(hub: &str, port: u8) -> Self {
        Self {
            hub: hub.to_string(),
            port,
            device_path: None,
            power_off_duration: Duration::from_millis(2000),
            settle_duration: Duration::from_millis(1000),
            device_timeout: Duration::from_secs(30),
            min_cycle_interval: Duration::from_secs(5),
            last_cycle: None,
            cycle_count: 0,
            successful_reads_after_cycle: 0,
            failed_reads_after_cycle: 0,
        }
    }

    /// Set the device path to monitor
    pub fn with_device_path(mut self, path: &Path) -> Self {
        self.device_path = Some(path.to_path_buf());
        self
    }

    /// Set power off duration
    pub fn with_power_off_duration(mut self, duration: Duration) -> Self {
        self.power_off_duration = duration;
        self
    }

    /// Set settle duration
    pub fn with_settle_duration(mut self, duration: Duration) -> Self {
        self.settle_duration = duration;
        self
    }

    /// Set device timeout
    pub fn with_device_timeout(mut self, timeout: Duration) -> Self {
        self.device_timeout = timeout;
        self
    }

    /// Set minimum cycle interval
    pub fn with_min_cycle_interval(mut self, interval: Duration) -> Self {
        self.min_cycle_interval = interval;
        self
    }

    /// Check if uhubctl is available
    pub fn check_uhubctl() -> Result<bool> {
        match Command::new("uhubctl").arg("--version").output() {
            Ok(output) => Ok(output.status.success()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(e).context("Failed to check uhubctl"),
        }
    }

    /// List available USB hubs with power switching capability
    pub fn list_hubs() -> Result<String> {
        let output = Command::new("uhubctl")
            .output()
            .context("Failed to run uhubctl")?;

        Ok(String::from_utf8_lossy(&output.stdout).to_string())
    }

    /// Power off the USB port
    pub fn power_off(&self) -> Result<()> {
        info!("Powering off USB port {}-{}", self.hub, self.port);

        let output = Command::new("uhubctl")
            .args(["-l", &self.hub, "-p", &self.port.to_string(), "-a", "off"])
            .output()
            .context("Failed to execute uhubctl")?;

        if !output.status.success() {
            bail!(
                "uhubctl power off failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        debug!("Power off successful");
        Ok(())
    }

    /// Power on the USB port
    pub fn power_on(&self) -> Result<()> {
        info!("Powering on USB port {}-{}", self.hub, self.port);

        let output = Command::new("uhubctl")
            .args(["-l", &self.hub, "-p", &self.port.to_string(), "-a", "on"])
            .output()
            .context("Failed to execute uhubctl")?;

        if !output.status.success() {
            bail!(
                "uhubctl power on failed: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        debug!("Power on successful");
        Ok(())
    }

    /// Wait for the device to appear (async)
    pub async fn wait_for_device(&self) -> Result<Option<Duration>> {
        let device_path = match &self.device_path {
            Some(p) => p,
            None => {
                // No device path configured, just wait a fixed time
                tokio::time::sleep(Duration::from_secs(2)).await;
                return Ok(None);
            }
        };

        let start = Instant::now();
        let poll_interval = Duration::from_millis(100);

        debug!("Waiting for device {:?} to appear...", device_path);

        while start.elapsed() < self.device_timeout {
            if device_path.exists() {
                let appear_time = start.elapsed();
                info!("Device appeared after {:?}", appear_time);
                return Ok(Some(appear_time));
            }
            tokio::time::sleep(poll_interval).await;
        }

        warn!(
            "Device did not appear within {:?}",
            self.device_timeout
        );
        Ok(None)
    }

    /// Wait for the device to appear (synchronous)
    pub fn wait_for_device_sync(&self) -> Result<Option<Duration>> {
        let device_path = match &self.device_path {
            Some(p) => p,
            None => {
                // No device path configured, just wait a fixed time
                std::thread::sleep(Duration::from_secs(2));
                return Ok(None);
            }
        };

        let start = Instant::now();
        let poll_interval = Duration::from_millis(100);

        debug!("Waiting for device {:?} to appear...", device_path);

        while start.elapsed() < self.device_timeout {
            if device_path.exists() {
                let appear_time = start.elapsed();
                info!("Device appeared after {:?}", appear_time);
                return Ok(Some(appear_time));
            }
            std::thread::sleep(poll_interval);
        }

        warn!(
            "Device did not appear within {:?}",
            self.device_timeout
        );
        Ok(None)
    }

    /// Check if enough time has passed since last cycle
    pub fn can_cycle(&self) -> bool {
        match self.last_cycle {
            Some(last) => last.elapsed() >= self.min_cycle_interval,
            None => true,
        }
    }

    /// Time until next cycle is allowed
    pub fn time_until_can_cycle(&self) -> Duration {
        match self.last_cycle {
            Some(last) => {
                let elapsed = last.elapsed();
                if elapsed >= self.min_cycle_interval {
                    Duration::ZERO
                } else {
                    self.min_cycle_interval - elapsed
                }
            }
            None => Duration::ZERO,
        }
    }

    /// Perform a complete power cycle (async)
    pub async fn cycle(&mut self, reason: PowerCycleReason) -> Result<PowerCycleResult> {
        info!("Starting power cycle (reason: {:?})", reason);
        let start = Instant::now();

        // Enforce minimum interval
        let wait_time = self.time_until_can_cycle();
        if wait_time > Duration::ZERO {
            debug!("Waiting {:?} before power cycle", wait_time);
            tokio::time::sleep(wait_time).await;
        }

        // Phase 1: Power off
        self.power_off()?;

        // Phase 2: Wait for discharge
        debug!("Waiting {:?} for discharge", self.power_off_duration);
        tokio::time::sleep(self.power_off_duration).await;

        // Phase 3: Power on
        self.power_on()?;

        // Phase 4: Wait for device
        let device_appear_time = self.wait_for_device().await?;
        let device_returned = device_appear_time.is_some();

        // Phase 5: Settle time
        if device_returned {
            debug!("Waiting {:?} for device to settle", self.settle_duration);
            tokio::time::sleep(self.settle_duration).await;
        }

        // Update state
        self.last_cycle = Some(Instant::now());
        self.cycle_count += 1;
        self.successful_reads_after_cycle = 0;
        self.failed_reads_after_cycle = 0;

        let result = PowerCycleResult {
            duration: start.elapsed(),
            device_returned,
            device_appear_time,
        };

        info!(
            "Power cycle complete: duration={:?}, device_returned={}",
            result.duration, result.device_returned
        );

        Ok(result)
    }

    /// Perform a complete power cycle (synchronous)
    pub fn cycle_sync(&mut self, reason: PowerCycleReason) -> Result<PowerCycleResult> {
        info!("Starting power cycle (reason: {:?})", reason);
        let start = Instant::now();

        // Enforce minimum interval
        let wait_time = self.time_until_can_cycle();
        if wait_time > Duration::ZERO {
            debug!("Waiting {:?} before power cycle", wait_time);
            std::thread::sleep(wait_time);
        }

        // Phase 1: Power off
        self.power_off()?;

        // Phase 2: Wait for discharge
        debug!("Waiting {:?} for discharge", self.power_off_duration);
        std::thread::sleep(self.power_off_duration);

        // Phase 3: Power on
        self.power_on()?;

        // Phase 4: Wait for device
        let device_appear_time = self.wait_for_device_sync()?;
        let device_returned = device_appear_time.is_some();

        // Phase 5: Settle time
        if device_returned {
            debug!("Waiting {:?} for device to settle", self.settle_duration);
            std::thread::sleep(self.settle_duration);
        }

        // Update state
        self.last_cycle = Some(Instant::now());
        self.cycle_count += 1;
        self.successful_reads_after_cycle = 0;
        self.failed_reads_after_cycle = 0;

        let result = PowerCycleResult {
            duration: start.elapsed(),
            device_returned,
            device_appear_time,
        };

        info!(
            "Power cycle complete: duration={:?}, device_returned={}",
            result.duration, result.device_returned
        );

        Ok(result)
    }

    /// Report the result of a read operation (for adaptive timing)
    pub fn report_read_result(&mut self, success: bool) {
        if success {
            self.successful_reads_after_cycle += 1;
        } else {
            self.failed_reads_after_cycle += 1;

            // If reads fail immediately after cycle, increase settle time
            if self.successful_reads_after_cycle == 0 && self.failed_reads_after_cycle > 2 {
                let new_settle = (self.settle_duration.as_millis() as u64 * 3 / 2)
                    .min(10_000);
                self.settle_duration = Duration::from_millis(new_settle);
                warn!(
                    "Increasing settle duration to {:?} due to failures",
                    self.settle_duration
                );
            }
        }
    }

    /// Get the number of power cycles performed
    pub fn cycle_count(&self) -> u32 {
        self.cycle_count
    }

    /// Get current settle duration
    pub fn settle_duration(&self) -> Duration {
        self.settle_duration
    }

    /// Check if device is currently accessible
    pub fn is_device_present(&self) -> bool {
        match &self.device_path {
            Some(p) => p.exists(),
            None => true, // Assume present if no path configured
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_power_controller_creation() {
        let controller = PowerController::new("2-1", 3)
            .with_device_path(Path::new("/dev/sdb"))
            .with_power_off_duration(Duration::from_secs(2))
            .with_settle_duration(Duration::from_secs(1));

        assert_eq!(controller.hub, "2-1");
        assert_eq!(controller.port, 3);
        assert_eq!(controller.power_off_duration, Duration::from_secs(2));
    }

    #[test]
    fn test_can_cycle() {
        let controller = PowerController::new("2-1", 1)
            .with_min_cycle_interval(Duration::from_secs(5));

        // Should be able to cycle initially
        assert!(controller.can_cycle());
    }

    #[test]
    fn test_time_until_can_cycle() {
        let controller = PowerController::new("2-1", 1)
            .with_min_cycle_interval(Duration::from_secs(5));

        // No previous cycle, should be zero
        assert_eq!(controller.time_until_can_cycle(), Duration::ZERO);
    }

    #[test]
    fn test_check_uhubctl() {
        // This just tests that the function doesn't panic
        let result = PowerController::check_uhubctl();
        assert!(result.is_ok());
    }
}
